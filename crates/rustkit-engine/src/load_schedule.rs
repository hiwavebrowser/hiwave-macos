//! Loading-order scheduling helpers (Phase 2):
//! - Media-query filtering so non-matching `<link rel=stylesheet media="...">` does not block paint.
//! - Demand-driven `@font-face` filtering by referenced `font-family` and document `unicode-range`
//!   (including CSS `content:` glyphs for icon fonts).
//! - Viewport + margin visibility checks for `<img loading="lazy">`.
//! - `<link rel="preconnect">` origin extraction.

use std::collections::{HashMap, HashSet};

use rustkit_css::{FontFaceRule, PropertyValue, Stylesheet};
use rustkit_dom::{Document, Node, NodeType};
use rustkit_layout::LayoutBox;
use rustkit_net::RequestDestination;
use tracing::{debug, info, warn};
use url::Url;

use crate::{Engine, EngineViewId, RelayoutCause, SheetLink, SheetRequest, SubresourceReferrer, LIVE_FRAME_MS, LIVE_NETWORK_SLICE};

/// Vertical scroll-margin distance (in CSS px) within which `<img loading="lazy">` starts fetching.
/// Matches Chrome's desktop fast-connection lazy-loading threshold (~1250 px).
pub(crate) const LAZY_IMAGE_MARGIN_PX: f32 = 1250.0;

/// Returns true when a `<link rel=stylesheet>`'s `media` attribute matches the current viewport
/// (and therefore blocks first render). Links with no `media` or an empty `media` always match.
pub(crate) fn stylesheet_media_matches(link: &Node, viewport: Option<(f32, f32)>) -> bool {
    let Some(media) = link.get_attribute("media") else {
        return true;
    };
    let trimmed = media.trim();
    if trimmed.is_empty() {
        return true;
    }
    let (w, h) = viewport.unwrap_or((1280.0, 800.0));
    rustkit_css::media_query_list_matches(trimmed, w, h)
}

/// Normalize a CSS font-family name (trim surrounding quotes and ASCII-lowercase).
pub(crate) fn normalize_family(raw: &str) -> String {
    raw.trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .trim()
        .to_ascii_lowercase()
}

/// Extract normalized family tokens from a CSS `font-family` value. Returns `true` if the value
/// contains an unresolved `var(...)` whose target family cannot be determined statically.
fn collect_family_list(value: &str, out: &mut HashSet<String>) -> bool {
    if value.contains("var(") || value.contains("VAR(") {
        return true;
    }
    for part in value.split(',') {
        let name = normalize_family(part);
        if !name.is_empty() {
            out.insert(name);
        }
    }
    false
}

/// Extract family names from a CSS `font` shorthand value if parseable.
fn collect_font_shorthand_families(value: &str, out: &mut HashSet<String>) -> bool {
    if value.contains("var(") || value.contains("VAR(") {
        return true;
    }
    if let Some(sh) = crate::engine_fonts::split_font_shorthand(value) {
        return collect_family_list(&sh.family, out);
    }
    false
}

/// Collect Unicode codepoints from a CSS `content:` property value (e.g. `"\e900"`, `'abc'`) so
/// icon fonts used only in `::before`/`::after` pseudo-elements are never pruned by `unicode-range`.
fn collect_css_content_chars(value: &str, chars: &mut HashSet<u32>) {
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let q = bytes[i];
        if q != b'"' && q != b'\'' {
            i += 1;
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i] != q {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 1;
                let hex_start = i;
                while i < bytes.len()
                    && i - hex_start < 6
                    && bytes[i].is_ascii_hexdigit()
                {
                    i += 1;
                }
                if i > hex_start {
                    if let Ok(cp) = u32::from_str_radix(&value[hex_start..i], 16) {
                        chars.insert(cp);
                    }
                    if i < bytes.len() && bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                } else if let Some(ch) = value[i..].chars().next() {
                    chars.insert(ch as u32);
                    i += ch.len_utf8();
                }
            } else if let Some(ch) = value[i..].chars().next() {
                chars.insert(ch as u32);
                i += ch.len_utf8();
            } else {
                break;
            }
        }
        if i < bytes.len() {
            i += 1;
        }
    }
}

/// Filter `@font-face` rules to those actually demanded by `document` and `stylesheets`:
/// 1. Family must be referenced in a `font-family`/`font` declaration (stylesheet or inline
///    `style` attribute) unless a dynamic `var(...)` font-family prevents static resolution.
/// 2. If `unicode-range` is specified, at least one codepoint in the document's text nodes or
///    CSS `content:` strings must fall within one of the declared intervals.
pub(crate) fn filter_demanded_font_faces(
    document: &Document,
    stylesheets: &[&Stylesheet],
    rules: Vec<FontFaceRule>,
) -> Vec<FontFaceRule> {
    if rules.is_empty() {
        return rules;
    }
    let mut referenced_families = HashSet::new();
    let mut has_dynamic_family = false;
    let mut doc_chars = HashSet::new();

    for sheet in stylesheets {
        for rule in &sheet.rules {
            for decl in &rule.declarations {
                let PropertyValue::Specified(ref val) = decl.value else {
                    continue;
                };
                if decl.property.eq_ignore_ascii_case("font-family") {
                    has_dynamic_family |= collect_family_list(val, &mut referenced_families);
                } else if decl.property.eq_ignore_ascii_case("font") {
                    has_dynamic_family |= collect_font_shorthand_families(val, &mut referenced_families);
                } else if decl.property.eq_ignore_ascii_case("content") {
                    collect_css_content_chars(val, &mut doc_chars);
                } else if decl.property.starts_with("--") {
                    // Custom properties often hold font-family stacks (e.g. `--font-sans: 'Inter', sans-serif`).
                    let _ = collect_family_list(val, &mut referenced_families);
                }
            }
        }
    }

    document.traverse(|node| match &node.node_type {
        NodeType::Text(text) => {
            for ch in text.chars() {
                doc_chars.insert(ch as u32);
            }
        }
        NodeType::Element { attributes, .. } => {
            if let Some(style) = attributes.get("style") {
                for decl in style.split(';') {
                    if let Some((prop, val)) = decl.split_once(':') {
                        let prop = prop.trim();
                        let val = val.trim();
                        if prop.eq_ignore_ascii_case("font-family") {
                            has_dynamic_family |= collect_family_list(val, &mut referenced_families);
                        } else if prop.eq_ignore_ascii_case("font") {
                            has_dynamic_family |=
                                collect_font_shorthand_families(val, &mut referenced_families);
                        }
                    }
                }
            }
        }
        _ => {}
    });

    // Pass 1: filter by referenced family and compute unicode-range hit per rule.
    let mut family_filtered: Vec<(FontFaceRule, bool)> = Vec::with_capacity(rules.len());
    let mut family_has_any_hit: HashSet<String> = HashSet::new();
    let mut bucket_has_hit: HashSet<(String, u16, u8, u8)> = HashSet::new();

    let style_disc = |s: rustkit_css::FontStyle| match s {
        rustkit_css::FontStyle::Normal => 0u8,
        rustkit_css::FontStyle::Italic => 1u8,
        rustkit_css::FontStyle::Oblique => 2u8,
    };

    for rule in rules {
        let fam = normalize_family(&rule.family);
        let family_needed = has_dynamic_family || referenced_families.contains(&fam);
        if !family_needed {
            continue;
        }
        let hits = match rule.unicode_range.as_deref() {
            Some(ur) => {
                let ranges = rustkit_layout::webfonts::parse_unicode_range(ur);
                ranges.is_empty()
                    || doc_chars
                        .iter()
                        .any(|&cp| ranges.iter().any(|&(lo, hi)| cp >= lo && cp <= hi))
            }
            None => true,
        };
        if hits {
            family_has_any_hit.insert(fam.clone());
            bucket_has_hit.insert((fam, rule.weight.0, style_disc(rule.style), rule.stretch as u8));
        }
        family_filtered.push((rule, hits));
    }

    // Pass 2: drop non-matching unicode-range subsets, EXCEPT keep one representative rule for a
    // `(family, weight, style, stretch)` bucket that has no matching subset when another weight/
    // style of the same family DOES match — preserving CSS Fonts §5.2 weight-before-range fallback.
    let mut kept_shadow_bucket: HashSet<(String, u16, u8, u8)> = HashSet::new();
    family_filtered
        .into_iter()
        .filter_map(|(rule, hits)| {
            if hits {
                return Some(rule);
            }
            let fam = normalize_family(&rule.family);
            let bucket = (fam.clone(), rule.weight.0, style_disc(rule.style), rule.stretch as u8);
            if family_has_any_hit.contains(&fam)
                && !bucket_has_hit.contains(&bucket)
                && kept_shadow_bucket.insert(bucket)
            {
                return Some(rule);
            }
            None
        })
        .collect()
}

/// Build a map from raw `NodeId` to `(top_y, bottom_y)` in document coordinates for every laid-out
/// box carrying a `node_id`. Used once per `plan_image_loads` pass to evaluate `<img loading="lazy">`.
pub(crate) fn collect_box_vertical_bounds(root: &LayoutBox) -> HashMap<usize, (f32, f32)> {
    fn walk(b: &LayoutBox, out: &mut HashMap<usize, (f32, f32)>) {
        if let Some(id) = b.node_id {
            let rect = b.dimensions.border_box();
            out.entry(id).or_insert((rect.y, rect.y + rect.height));
        }
        for child in &b.children {
            walk(child, out);
        }
    }
    let mut map = HashMap::new();
    walk(root, &mut map);
    map
}

/// Returns true if `img_node` has `loading="lazy"` AND should currently be deferred because its
/// laid-out box lies outside `[scroll_y - margin, scroll_y + viewport_h + margin]` (or has no box).
pub(crate) fn should_defer_lazy_image(
    document: &Document,
    node_raw: usize,
    box_bounds: Option<&HashMap<usize, (f32, f32)>>,
    scroll_y: f32,
    viewport_h: f32,
) -> bool {
    let Some(node) = document.get_node(rustkit_dom::NodeId::new(node_raw)) else {
        return false;
    };
    let is_lazy = node
        .get_attribute("loading")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("lazy"));
    if !is_lazy {
        return false;
    }
    // Only defer once we have a layout tree so we know the image's real document position.
    let Some(bounds) = box_bounds else {
        return false;
    };
    let Some(&(top, bottom)) = bounds.get(&node_raw) else {
        // `display: none` or unlaid-out lazy image: defer until visible.
        return true;
    };
    let visible_top = scroll_y - LAZY_IMAGE_MARGIN_PX;
    let visible_bottom = scroll_y + viewport_h + LAZY_IMAGE_MARGIN_PX;
    bottom < visible_top || top > visible_bottom
}

/// Discover `<link rel="preconnect" href="...">` origins from `document` (deduplicated).
pub(crate) fn discover_preconnect_origins(document: &Document, base_url: Option<&Url>) -> Vec<Url> {
    let mut seen = HashSet::new();
    let mut origins = Vec::new();
    for link in document.get_elements_by_tag_name("link") {
        let Some(rel) = link.get_attribute("rel") else {
            continue;
        };
        let is_preconnect = rel
            .split_ascii_whitespace()
            .any(|t| t.eq_ignore_ascii_case("preconnect"));
        if !is_preconnect {
            continue;
        }
        let Some(href) = link.get_attribute("href").map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let resolved = match base_url {
            Some(base) => base.join(href).ok(),
            None => Url::parse(href).ok(),
        };
        if let Some(url) = resolved.filter(|u| matches!(u.scheme(), "http" | "https")) {
            let origin_str = url.origin().ascii_serialization();
            if seen.insert(origin_str) {
                origins.push(url);
            }
        }
    }
    origins
}

impl Engine {
    /// Fire background DNS + TCP/TLS/H2 warmups for `<link rel="preconnect">` origins in `id`.
    pub(crate) fn warm_preconnect_origins(&self, id: EngineViewId) {
        let Some(view) = self.views.get(&id) else {
            return;
        };
        let Some(document) = view.document.as_ref() else {
            return;
        };
        let origins = discover_preconnect_origins(document.as_ref(), view.base_url().as_ref());
        if origins.is_empty() {
            return;
        }
        let client = self
            .loader
            .client()
            .clone()
            .with_address_policy(rustkit_http::AddressPolicy::PublicOnly);
        for origin_url in origins.into_iter().take(6) {
            let client = client.clone();
            let _ = crate::script_net::spawn_on_net(async move {
                client.preconnect(&origin_url).await;
            });
        }
    }

    /// Split stylesheet links into render-blocking (matching current viewport media) and
    /// non-blocking requests, deduplicated by [`SheetRequest`].
    pub(crate) fn partition_stylesheet_links(
        document: &Document,
        links: &[SheetLink],
        viewport: Option<(f32, f32)>,
    ) -> (HashSet<SheetRequest>, Vec<SheetRequest>, Vec<SheetRequest>) {
        let mut seen = HashSet::new();
        let mut blocking = Vec::new();
        let mut nonblocking = Vec::new();
        for link in links {
            if seen.contains(&link.request) {
                continue;
            }
            let matches_media = document
                .get_node(link.owner)
                .is_none_or(|n| stylesheet_media_matches(&n, viewport));
            if matches_media {
                seen.insert(link.request.clone());
                blocking.push(link.request.clone());
            } else {
                nonblocking.push(link.request.clone());
            }
        }
        // A print link can precede a screen link to the same sheet. Give the
        // first matching owner the fetch slot while keeping every cascade owner.
        nonblocking.retain(|request| seen.insert(request.clone()));
        (seen, blocking, nonblocking)
    }

    /// Spawn non-matching media stylesheets onto `rustkit-net` so they settle in `live_sheets`
    /// without blocking first render.
    pub(crate) fn spawn_nonblocking_stylesheets(
        &self,
        id: EngineViewId,
        requests: Vec<SheetRequest>,
        referrer: &SubresourceReferrer,
        deadline: tokio::time::Instant,
        inspector: &std::sync::Arc<crate::inspector::Inspector>,
        page_url: Option<&Url>,
    ) -> Vec<crate::script_net::LiveFuture<(SheetRequest, Option<Stylesheet>)>> {
        if !self.config.post_load_requests_live || requests.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(requests.len());
        for request in requests {
            let mut get = referrer.get_for(request.url.clone(), RequestDestination::Style);
            get.blob = self.blob_of(id, &request.url);
            let loader = self.loader.clone();
            let inspector = inspector.clone();
            let page = page_url.cloned();
            let req_clone = request.clone();
            let work = async move {
                let sheet =
                    Self::fetch_stylesheet(loader, inspector, get, req_clone.clone(), deadline, page)
                        .await;
                (req_clone, sheet)
            };
            let fut: crate::script_net::LiveFuture<(SheetRequest, Option<Stylesheet>)> =
                match crate::script_net::spawn_on_net(work) {
                    Ok(spawned) => Box::pin(async move { spawned.await.unwrap_or((request, None)) }),
                    Err(inline) => Box::pin(inline),
                };
            out.push(fut);
        }
        out
    }

    /// Remove `<img loading="lazy">` elements outside the viewport + 1250 px scroll margin.
    pub(crate) fn retain_visible_or_eager_images(
        &self,
        id: EngineViewId,
        document: &Document,
        elements: &mut Vec<(usize, String, Url)>,
    ) {
        let has_lazy = elements.iter().any(|(node, _, _)| {
            document
                .get_node(rustkit_dom::NodeId::new(*node))
                .and_then(|n| n.get_attribute("loading").map(|v| v.trim().eq_ignore_ascii_case("lazy")))
                .unwrap_or(false)
        });
        if !has_lazy {
            return;
        }
        let Some(view) = self.views.get(&id) else {
            return;
        };
        let box_bounds = view.layout.as_deref().map(collect_box_vertical_bounds);
        let scroll_y = view.scroll_offset.1;
        let viewport_h = self.view_viewport(id).map_or(800.0, |(_, h)| h);
        elements.retain(|(node, _, _)| {
            !should_defer_lazy_image(document, *node, box_bounds.as_ref(), scroll_y, viewport_h)
        });
    }

    /// Pre-fetch all eligible same-origin iframe documents concurrently for `drive_frames`.
    pub(crate) async fn prefetch_same_origin_frames(
        &self,
        requests: &[rustkit_bindings::FrameRequest],
        ancestry: &[Option<Url>],
        page_url: Option<&Url>,
        referrer: &SubresourceReferrer,
        max_depth: usize,
    ) -> HashMap<usize, Result<rustkit_net::Response, rustkit_net::NetError>> {
        let mut prefetched = HashMap::new();
        if requests.len() <= 1 || ancestry.len() > max_depth {
            return prefetched;
        }
        let unfragmented = |u: &Url| {
            let mut u = u.clone();
            u.set_fragment(None);
            u
        };
        let mut to_fetch = Vec::new();
        for req in requests {
            if req.sandbox.is_some() {
                continue;
            }
            let Some(target) = req.url.as_deref().and_then(|u| Url::parse(u).ok()) else {
                continue;
            };
            if target.scheme() == "about" {
                continue;
            }
            if !page_url.is_some_and(|page| page.origin() == target.origin()) {
                continue;
            }
            let wanted = unfragmented(&target);
            if ancestry.iter().flatten().filter(|u| unfragmented(u) == wanted).count() >= 2 {
                continue;
            }
            let mut asked = referrer.get_for(target.clone(), RequestDestination::Iframe);
            asked.cache_site =
                rustkit_http::fetch_site::framed_site(asked.cache_site.as_deref(), &target);
            let loader = self.loader.clone();
            let node = req.node;
            to_fetch.push(async move {
                let res = match crate::script_net::spawn_on_net(async move { loader.fetch(asked).await }) {
                    Ok(done) => done.await.unwrap_or_else(|| {
                        Err(rustkit_net::NetError::RequestFailed("frame fetch panicked".into()))
                    }),
                    Err(work) => work.await,
                };
                (node, res)
            });
        }
        if to_fetch.len() > 1 {
            for (node, res) in futures::future::join_all(to_fetch).await {
                prefetched.insert(node, res);
            }
        }
        prefetched
    }

    /// Settle background remote `@font-face` fetches and trigger one batched relayout if any loaded.
    pub(crate) async fn settle_live_fonts(&mut self, id: EngineViewId) -> bool {
        let landed = match self.views.get_mut(&id) {
            Some(view) if crate::script_net::has_net_runtime() => {
                crate::script_net::drain_ready_live(&mut view.live_fonts).await
            }
            Some(view) => crate::script_net::settle_live(&mut view.live_fonts, LIVE_NETWORK_SLICE).await,
            None => return false,
        };
        if landed.is_empty() {
            return false;
        }
        let (mut fonts_loaded, mut failed) = (0usize, false);
        for (keys, family, outcome) in landed {
            // One copy, whichever rules name the file.
            let outcome = outcome.and_then(crate::engine_fonts::readable_font).map(std::sync::Arc::new);
            if let Err(reason) = &outcome {
                warn!(%family, %reason, "Async web font not loaded");
            }
            for key in keys {
                if let Some(view) = self.views.get_mut(&id) {
                    view.fonts_in_flight.remove(&key);
                    if outcome.is_err() {
                        view.fonts_failed.get_mut().insert(key.clone());
                        failed = true;
                    }
                }
                if let Ok(bytes) = &outcome {
                    self.lctx.font_loader.insert_shared(key, bytes.clone());
                    fonts_loaded += 1;
                }
            }
        }
        if let Some(view) = self.views.get_mut(&id).filter(|_| failed) {
            let view = &mut **view;
            view.late_fonts.failed(view.fonts_failed.get_mut());
        }
        let mut relaid_out = false;
        if fonts_loaded > 0 {
            self.trim_web_fonts();
            info!(count = fonts_loaded, "Applied remote web fonts asynchronously");
            match self.relayout_for(id, RelayoutCause::FontLoaded) {
                Ok(()) => relaid_out = true,
                Err(e) => debug!(?id, error = %e, "relayout after async web fonts failed"),
            }
        }
        // In this turn: a failure alone wakes no other.
        relaid_out | (failed && self.ask_for_late_fonts(id))
    }

    /// Drain completed live image fetches and trigger a frame-coalesced relayout when due.
    pub(crate) async fn settle_live_images(&mut self, id: EngineViewId, next_timer_ms: &mut Option<u64>) -> bool {
        let mut fetched = Vec::new();
        if let Some(view) = self.views.get_mut(&id) {
            if let Some(batch) = view.markup_images.as_mut() {
                fetched = crate::script_net::drain_ready_live(&mut batch.jobs).await;
                let expired = tokio::time::Instant::now() >= batch.until;
                if batch.jobs.is_empty() || expired {
                    let late = std::mem::take(&mut batch.jobs);
                    view.live_images.extend(late);
                    view.markup_images = None;
                    if view.load_tail.is_some() {
                        *next_timer_ms = Some(0);
                    }
                }
            }
        }
        fetched.extend(match self.views.get_mut(&id) {
            Some(view) if crate::script_net::has_net_runtime() => {
                crate::script_net::drain_ready_live(&mut view.live_images).await
            }
            Some(view) => crate::script_net::settle_live(&mut view.live_images, LIVE_NETWORK_SLICE).await,
            None => Vec::new(),
        });
        let mut arrived = 0;
        for images in fetched {
            arrived += self.keep_fetched_images(id, images);
        }
        let flush_images = self.coalesce_live_image_relayout(id, arrived, next_timer_ms);
        if flush_images > 0 {
            // A late stylesheet or font may have changed the display list
            // since discovery. Only carry forward an already current plan.
            let planned = self.views.get(&id).is_some_and(|v| v.images_planned_for == v.frame_generation);
            info!(count = flush_images, "Loaded images added by live page scripts");
            let mut relaid = false;
            match self.relayout_for(id, RelayoutCause::ImageLoaded { count: flush_images }) {
                Ok(()) => relaid = true,
                Err(e) => debug!(?id, error = %e, "relayout after live images failed"),
            }
            if let Some(view) = self.views.get_mut(&id).filter(|_| planned && relaid) {
                view.images_planned_for = view.frame_generation;
            }
            return relaid;
        }
        false
    }

    /// Coalesce live image arrivals on a frame interval so bursts don't relayout once per image.
    pub(crate) fn coalesce_live_image_relayout(
        &mut self,
        id: EngineViewId,
        arrived: usize,
        next_timer_ms: &mut Option<u64>,
    ) -> usize {
        let Some(view) = self.views.get_mut(&id) else {
            return 0;
        };
        if arrived > 0 {
            view.pending_image_relayout_count += arrived;
        }
        if view.pending_image_relayout_count == 0 {
            return 0;
        }
        // Another live turn (e.g. video) must not restart the full frame wait.
        if !view.live_images.is_empty() || view.markup_images.is_some() {
            let since = view.pending_image_relayout_since.get_or_insert_with(std::time::Instant::now);
            let elapsed = since.elapsed().as_millis();
            if elapsed < u128::from(LIVE_FRAME_MS) {
                let remaining = LIVE_FRAME_MS - elapsed as u64;
                *next_timer_ms = Some(next_timer_ms.map_or(remaining, |ms| ms.min(remaining)));
                return 0;
            }
        }
        view.pending_image_relayout_since = None;
        std::mem::take(&mut view.pending_image_relayout_count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustkit_css::FontDisplayValue;

    fn make_face(family: &str, unicode_range: Option<&str>) -> FontFaceRule {
        FontFaceRule {
            family: family.to_string(),
            src: format!("https://cdn.test/{family}.woff2"),
            weight: rustkit_css::FontWeight::NORMAL,
            weights: None,
            stretches: None,
            variations: None,
            style: rustkit_css::FontStyle::Normal,
            stretch: rustkit_css::FontStretch::Normal,
            unicode_range: unicode_range.map(str::to_string),
            display: FontDisplayValue::Swap,
        }
    }

    #[test]
    fn filter_demanded_font_faces_skips_unused_families_and_unicode_ranges() {
        let doc = Document::parse_html("<html><body><p>Hello world</p></body></html>").unwrap();
        let sheet = Stylesheet::parse("body { font-family: 'UsedFont', sans-serif; }").unwrap();
        let rules = vec![
            make_face("UsedFont", Some("U+0000-00FF")),
            make_face("UsedFont", Some("U+0400-04FF")), // Cyrillic — unused
            make_face("UnusedFont", None),
        ];
        let kept = filter_demanded_font_faces(&doc, &[&sheet], rules);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].family, "UsedFont");
        assert_eq!(kept[0].unicode_range.as_deref(), Some("U+0000-00FF"));
    }

    #[test]
    fn filter_demanded_font_faces_keeps_icon_font_used_in_css_content() {
        let doc = Document::parse_html("<html><body><i class='icon'></i></body></html>").unwrap();
        let sheet = Stylesheet::parse(
            ".icon { font-family: 'Icons'; } .icon::before { content: \"\\e900\"; }",
        )
        .unwrap();
        let rules = vec![
            make_face("Icons", Some("U+E900-E9FF")),
            make_face("Icons", Some("U+F000-F0FF")),
        ];
        let kept = filter_demanded_font_faces(&doc, &[&sheet], rules);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].unicode_range.as_deref(), Some("U+E900-E9FF"));
    }

    #[test]
    fn stylesheet_media_matches_distinguishes_print_and_screen() {
        let doc = Document::parse_html(
            r#"<html><head>
                <link id="a" rel="stylesheet" href="a.css">
                <link id="p" rel="stylesheet" media="print" href="p.css">
                <link id="m" rel="stylesheet" media="(max-width: 480px)" href="m.css">
                <link id="d" rel="stylesheet" media="(min-width: 800px)" href="d.css">
            </head></html>"#,
        )
        .unwrap();
        let vp = Some((1280.0, 800.0));
        assert!(stylesheet_media_matches(&doc.get_element_by_id("a").unwrap(), vp));
        assert!(!stylesheet_media_matches(&doc.get_element_by_id("p").unwrap(), vp));
        assert!(!stylesheet_media_matches(&doc.get_element_by_id("m").unwrap(), vp));
        assert!(stylesheet_media_matches(&doc.get_element_by_id("d").unwrap(), vp));
    }

    #[test]
    fn should_defer_lazy_image_respects_viewport_and_margin() {
        let doc = Document::parse_html(
            r#"<html><body>
                <img id="eager" src="/e.png">
                <img id="near" loading="lazy" src="/n.png">
                <img id="far" loading="lazy" src="/f.png">
            </body></html>"#,
        )
        .unwrap();
        let eager = doc.get_element_by_id("eager").unwrap().id.raw();
        let near = doc.get_element_by_id("near").unwrap().id.raw();
        let far = doc.get_element_by_id("far").unwrap().id.raw();
        let mut bounds = HashMap::new();
        bounds.insert(eager, (4000.0, 4100.0));
        bounds.insert(near, (1500.0, 1600.0));
        bounds.insert(far, (3000.0, 3100.0));

        // At scroll_y=0, viewport_h=800, margin=1250 -> visible window reaches y=2050.
        assert!(!should_defer_lazy_image(&doc, eager, Some(&bounds), 0.0, 800.0));
        assert!(!should_defer_lazy_image(&doc, near, Some(&bounds), 0.0, 800.0));
        assert!(should_defer_lazy_image(&doc, far, Some(&bounds), 0.0, 800.0));
        // After scrolling to y=1200 -> visible window reaches y=3250, so `far` loads!
        assert!(!should_defer_lazy_image(&doc, far, Some(&bounds), 1200.0, 800.0));
    }

    #[test]
    fn discover_preconnect_origins_deduplicates_http_and_https_origins() {
        let doc = Document::parse_html(
            r#"<html><head>
                <link rel="preconnect" href="https://cdn.example.com/path">
                <link rel="preconnect" href="https://cdn.example.com/other">
                <link rel="dns-prefetch preconnect" href="https://fonts.example.com">
                <link rel="stylesheet" href="https://ignored.example.com/a.css">
            </head></html>"#,
        )
        .unwrap();
        let origins = discover_preconnect_origins(&doc, None);
        assert_eq!(origins.len(), 2);
        assert_eq!(origins[0].origin().ascii_serialization(), "https://cdn.example.com");
        assert_eq!(origins[1].origin().ascii_serialization(), "https://fonts.example.com");
    }
}
