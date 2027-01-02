use super::*;

/// The pieces of a `font` shorthand value, as longhand-ready strings.
#[derive(Debug, PartialEq)]
pub(crate) struct FontShorthand {
    /// Tokens before the size: style / variant / weight / stretch keywords.
    pub(crate) prefix: Vec<String>,
    /// The size, as a length string (`20px`, `1.5em`; keywords mapped to px).
    pub(crate) size: String,
    /// The `/line-height` part, if given.
    pub(crate) line_height: Option<String>,
    /// Everything after the size, verbatim: the family list.
    pub(crate) family: String,
}

/// Split a `font` shorthand into its longhands. `None` for the system-font
/// keywords (caption, menu, ...) and for values with no size or no family —
/// an invalid shorthand must not partially apply.
pub(crate) fn split_font_shorthand(value: &str) -> Option<FontShorthand> {
    let value = value.trim();
    if matches!(
        value.to_ascii_lowercase().as_str(),
        "caption" | "icon" | "menu" | "message-box" | "small-caption" | "status-bar"
    ) {
        return None;
    }
    // Outside parentheses: `clamp(1rem, 2vw, 2rem)/calc(1.25 / .875)` is one.
    let tokens = split_top_level_whitespace(value);
    let split_slash = |t: &str| -> Option<usize> {
        let mut depth = 0i32;
        t.bytes().position(|b| {
            depth += i32::from(b == b'(') - i32::from(b == b')');
            b == b'/' && depth == 0
        })
    };
    // The size is the first token that is a length, a size keyword, or a
    // `size/line-height` pair. Everything before is prefix, after is family.
    let size_keyword = |t: &str| -> Option<&'static str> {
        Some(match t {
            "xx-small" => "9px",
            "x-small" => "10px",
            "small" => "13px",
            "medium" => "16px",
            "large" => "18px",
            "x-large" => "24px",
            "xx-large" => "32px",
            "xxx-large" => "48px",
            _ => return None,
        })
    };
    // A bare number is a weight (`font: 300 30px serif`), never a size:
    // font-size takes no unitless value but `0`.
    let is_length = |t: &str| {
        (t.starts_with(|c: char| c.is_ascii_digit() || c == '.') || t.ends_with(')'))
            && (t == "0" || t.parse::<f32>().is_err())
            && parse_length(t).is_some()
    };
    let idx = tokens.iter().position(|t| {
        let size = &t[..split_slash(t).unwrap_or(t.len())];
        let lower = size.to_ascii_lowercase();
        size_keyword(&lower).is_some() || is_length(size)
    })?;
    let (size_part, lh_part) = match split_slash(tokens[idx]) {
        Some(at) => (&tokens[idx][..at], Some(&tokens[idx][at + 1..])),
        None => (tokens[idx], None),
    };
    let lower = size_part.to_ascii_lowercase();
    let size = size_keyword(&lower)
        .map(str::to_string)
        .unwrap_or_else(|| size_part.to_string());
    // `20px / 1.5` with spaces around the slash also occurs in the wild.
    let mut rest = idx + 1;
    let mut line_height = lh_part.filter(|s| !s.is_empty()).map(str::to_string);
    if line_height.is_none() && lh_part == Some("") && rest < tokens.len() {
        line_height = Some(tokens[rest].to_string());
        rest += 1;
    } else if line_height.is_none() && tokens.get(rest) == Some(&"/") {
        line_height = tokens.get(rest + 1).map(|s| s.to_string());
        rest += 2;
    }
    let family = tokens.get(rest..)?.join(" ");
    if family.is_empty() {
        return None;
    }
    // Every token before the size is a style, variant, weight or stretch
    // keyword; anything else makes the shorthand invalid, so it is dropped
    // rather than resetting style, weight and line-height.
    // An angle is only an `oblique <angle>` argument, in any angle unit.
    let is_angle = |t: &str| {
        ["deg", "grad", "rad", "turn"]
            .iter()
            .find_map(|unit| t.strip_suffix(unit))
            .is_some_and(|n| n.parse::<f32>().is_ok())
    };
    let prefix_ok = tokens[..idx].iter().enumerate().all(|(i, t)| {
        let t = t.to_ascii_lowercase();
        let after_oblique = i > 0 && tokens[i - 1].eq_ignore_ascii_case("oblique");
        matches!(
            t.as_str(),
            "normal"
                | "italic"
                | "oblique"
                | "small-caps"
                | "bold"
                | "bolder"
                | "lighter"
                | "ultra-condensed"
                | "extra-condensed"
                | "condensed"
                | "semi-condensed"
                | "semi-expanded"
                | "expanded"
                | "extra-expanded"
                | "ultra-expanded"
        ) || t.parse::<f32>().is_ok_and(|w| (1.0..=1000.0).contains(&w))
            || (after_oblique && is_angle(&t))
    });
    if !prefix_ok {
        return None;
    }
    Some(FontShorthand {
        prefix: tokens[..idx].iter().map(|s| s.to_string()).collect(),
        size,
        line_height,
        family,
    })
}

/// Where a `@font-face` `src` resolves to, given the document it came from.
#[derive(Debug)]
pub(crate) enum FontSource {
    /// Decoded `data:` payload — nothing to fetch.
    Data(Vec<u8>),
    /// A local file. Only reachable from about:/file: documents.
    File(std::path::PathBuf),
    /// Needs the network.
    Remote(Url),
    /// Refused, with the reason for the log line.
    Blocked(&'static str),
}

/// Resolve a `@font-face` `src` against the document's base URL.
///
/// The one security rule: a remote (http/https) document never reads the
/// local filesystem, whatever its stylesheet says. Local documents (inline
/// content via `load_html`, whose base is about:blank; and file: documents)
/// may — that is how parity-capture and the WPT runner hand the engine a
/// font file the way wptserve would have served it.
pub(crate) fn resolve_font_source(base: Option<&Url>, src: &str) -> FontSource {
    let src = src.trim();
    if src.get(..5).is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:")) {
        return match decode_data_url(src) {
            Some(bytes) => FontSource::Data(bytes),
            None => FontSource::Blocked("undecodable data: URI"),
        };
    }
    let document_is_local = base
        .map(|b| matches!(b.scheme(), "about" | "file"))
        .unwrap_or(true);
    // `C:\fonts\x.ttf` parses as a URL with scheme `c` on every platform,
    // which used to send a Windows absolute path down the "unsupported URL
    // scheme" arm. Real schemes are at least two characters.
    if let Some(url) = Url::parse(src).ok().filter(|u| u.scheme().len() > 1) {
        return match url.scheme() {
            "http" | "https" => FontSource::Remote(url),
            "file" if document_is_local => url
                .to_file_path()
                .map(FontSource::File)
                .unwrap_or(FontSource::Blocked("file: URL is not a local path")),
            "file" => FontSource::Blocked("a remote document may not load file: fonts"),
            _ => FontSource::Blocked("unsupported URL scheme"),
        };
    }
    match base {
        Some(b) if matches!(b.scheme(), "http" | "https") => b
            .join(src)
            .map(FontSource::Remote)
            .unwrap_or(FontSource::Blocked("unresolvable relative URL")),
        Some(b) if b.scheme() == "file" => b
            .join(src)
            .ok()
            .and_then(|u| u.to_file_path().ok())
            .map(FontSource::File)
            .unwrap_or(FontSource::Blocked("unresolvable relative file path")),
        _ => {
            let path = std::path::Path::new(src);
            if path.is_absolute() {
                FontSource::File(path.to_path_buf())
            } else {
                FontSource::Blocked("relative source with no document base (inline content)")
            }
        }
    }
}

/// `data:[<mediatype>][;base64],<payload>` → bytes. Fonts ship base64; the
/// percent-encoded form is decoded too so a valid URI never fails here.
/// Resolve every relative `url(...)` in an EXTERNAL stylesheet against the
/// stylesheet's own URL, returning CSS in which those references are absolute.
///
/// CSS Values 4 §4.2: a relative URL in a style sheet resolves against the
/// sheet's URL, not the document's. The engine resolves `@font-face` sources,
/// background images and the rest against the view's URL later, so a sheet on
/// a CDN (`github.githubassets.com/assets/x.css` → `url(MonaSans.woff2)`) was
/// fetched from the page's origin and 404ed. Absolutising at load time fixes
/// every consumer at once. Comments and quoted strings outside `url(` are
/// copied untouched; `data:`, already-absolute and fragment-only (`#id`)
/// references are left as written.
pub(crate) fn absolutize_css_urls(css: &str, sheet_url: &Url) -> String {
    let b = css.as_bytes();
    let mut out = String::with_capacity(css.len() + 64);
    let mut i = 0;
    let mut copied = 0;
    while i < b.len() {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i = css[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2);
            }
            q @ (b'"' | b'\'') => {
                let mut j = i + 1;
                while j < b.len() && b[j] != q {
                    j += if b[j] == b'\\' { 2 } else { 1 };
                }
                i = (j + 1).min(b.len());
            }
            b'u' | b'U'
                if b.len() >= i + 4
                    && b[i..i + 4].eq_ignore_ascii_case(b"url(")
                    && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'-' || b[i - 1] == b'_')) =>
            {
                let arg_start = i + 4;
                // A quoted argument ends at its closing quote: a `)` inside it is part of the URL
                // (`url("a_(1).png")`); the first `)` after the quote closes the function.
                let lead = css[arg_start..].len() - css[arg_start..].trim_start().len();
                let (raw_end, close) = match b.get(arg_start + lead) {
                    Some(&q @ (b'"' | b'\'')) => {
                        let mut j = arg_start + lead + 1;
                        while j < b.len() && b[j] != q {
                            j += if b[j] == b'\\' { 2 } else { 1 };
                        }
                        let after = (j + 1).min(b.len());
                        let Some(close) = css[after..].find(')').map(|e| after + e) else {
                            break;
                        };
                        (after, close)
                    }
                    _ => {
                        let Some(close) = css[arg_start..].find(')').map(|e| arg_start + e) else {
                            break;
                        };
                        (close, close)
                    }
                };
                let raw = css[arg_start..raw_end].trim();
                let (quote, inner) = match raw.as_bytes().first() {
                    Some(&q @ (b'"' | b'\'')) if raw.len() >= 2 && raw.as_bytes()[raw.len() - 1] == q => {
                        (Some((q as char).to_string()), &raw[1..raw.len() - 1])
                    }
                    _ => (None, raw),
                };
                if let Some(abs) = absolutize_one(inner, sheet_url) {
                    out.push_str(&css[copied..arg_start]);
                    let q = quote.unwrap_or_else(|| "\"".to_string());
                    out.push_str(&q);
                    out.push_str(&abs.replace('\\', "\\\\").replace(&q, &format!("\\{q}")));
                    out.push_str(&q);
                    copied = close;
                }
                i = close + 1;
            }
            _ => i += 1,
        }
    }
    out.push_str(&css[copied.min(css.len())..]);
    out
}

pub(crate) fn absolutize_one(reference: &str, base: &Url) -> Option<String> {
    let r = reference.trim();
    if r.is_empty() || r.starts_with('#') {
        return None;
    }
    // Already absolute (any scheme, incl. data:) — leave exactly as written.
    if Url::parse(r).is_ok() {
        return None;
    }
    base.join(r).ok().map(|u| u.to_string())
}

pub(crate) fn decode_data_url(src: &str) -> Option<Vec<u8>> {
    let rest = src.get(5..)?;
    // Fetch serializes a data: URL without its fragment, so
    // `data:font/ttf;base64,AAEC#x` is the three bytes `AAEC`, not a
    // base64 error. Same rule as `rustkit_net::decode_data_url` (#712).
    let rest = rest.split_once('#').map_or(rest, |(before, _)| before);
    let (meta, payload) = rest.split_once(',')?;
    if meta.to_ascii_lowercase().contains(";base64") {
        use base64::Engine as _;
        let compact: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD.decode(compact).ok()
    } else {
        Some(percent_decode(payload))
    }
}

pub(crate) fn percent_decode(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

/// A font file's fetch: the faces it is for, a family of theirs, and the bytes or why there are none.
pub(crate) type FetchedFont = (Vec<rustkit_layout::FontCacheKey>, String, Result<Vec<u8>, String>);

impl Engine {
    // -----------------------------------------------------------------
    // Web fonts (@font-face)
    //
    // The parse (#124) and the partitioned loader (#128/#129) landed with
    // no caller: `FontLoader::load_font` tracked rules and fetched nothing,
    // so every `@font-face` family fell through to the platform fallback.
    // This is the missing middle: collect the document's rules, fetch the
    // bytes (local sources synchronously, remote ones with the other
    // subresources), file them in the view's partition, and hand that
    // partition's faces to the text stack before each layout and paint.
    // -----------------------------------------------------------------

    /// The font-cache partition of view `id`: the site of its top-level page
    /// ([`Self::top_site`]), so a frame's faces are filed under its page; the
    /// opaque bucket for inline/about:/file: content.
    pub(crate) fn font_site(&self, id: EngineViewId) -> rustkit_layout::TopLevelSite {
        self.cache_site(id)
            .map_or_else(rustkit_layout::TopLevelSite::opaque, |site| rustkit_layout::TopLevelSite::from_site(&site))
    }

    pub(crate) fn layout_font_face(rule: &rustkit_css::FontFaceRule) -> rustkit_layout::FontFaceRule {
        use rustkit_css::FontDisplayValue as D;
        use rustkit_layout::FontDisplay as L;
        rustkit_layout::FontFaceRule {
            family: rule.family.clone(),
            src: rule.src.clone(),
            weight: rule.weight,
            weights: rule.weights,
            stretches: rule.stretches,
            variations: rule.variations.clone(),
            style: rule.style,
            stretch: rule.stretch,
            unicode_range: rule.unicode_range.clone(),
            display: match rule.display {
                D::Auto => L::Auto,
                D::Block => L::Block,
                D::Swap => L::Swap,
                D::Fallback => L::Fallback,
                D::Optional => L::Optional,
            },
        }
    }

    /// The cache key of a rule's face in `partition`, for a document at `base`: the rule's descriptors and
    /// the whole list of its sources as they are fetched. Two rules that are alike up to their first source,
    /// or are written alike in two directories, are two faces.
    pub(crate) fn font_key(
        partition: &rustkit_layout::TopLevelSite,
        base: Option<&Url>,
        rule: &rustkit_css::FontFaceRule,
    ) -> rustkit_layout::FontCacheKey {
        let sources = std::iter::once(&rule.src).chain(&rule.more_src).map(|src| source_address(base, src)).collect();
        rustkit_layout::FontCacheKey::new(partition.clone(), &Self::layout_font_face(rule)).with_sources(sources)
    }

    /// Every `@font-face` a view's document declares, in the order the cascade
    /// has its sheets (`sheet_document_order`). A sheet outside that order (its
    /// link was just disabled or removed) comes first, so it overrides nothing.
    pub(crate) fn view_font_face_rules(&self, id: EngineViewId) -> Vec<rustkit_css::FontFaceRule> {
        let Some(view) = self.views.get(&id) else {
            return Vec::new();
        };
        let Some(document) = view.document.as_ref() else {
            return Vec::new();
        };
        let javascript_enabled = self.config.javascript_enabled;
        let inline = self.lctx.inline_sheets(document, Some(&*view.lay), javascript_enabled);
        let external = &view.external_stylesheets;
        let order =
            sheet_document_order(document, &inline, external.len(), &view.external_sheet_owners, javascript_enabled);
        let mut placed = vec![false; external.len()];
        let mut rules = Vec::new();
        for (sheet, _) in &order {
            match sheet {
                SheetRef::Inline(i) => rules.extend(inline[*i].1.font_face_rules()),
                SheetRef::External(i) => {
                    placed[*i] = true;
                    rules.extend(external[*i].font_face_rules());
                }
            }
        }
        let mut unplaced: Vec<_> =
            external.iter().zip(placed).filter(|(_, placed)| !placed).flat_map(|(s, _)| s.font_face_rules()).collect();
        unplaced.append(&mut rules);
        for text in document.root().adopted_styles() {
            unplaced.extend(Stylesheet::parse(&text).into_iter().flat_map(|sheet| sheet.font_face_rules()));
        }
        unplaced
    }

    /// Load every face reachable WITHOUT the network — `data:` payloads,
    /// `file:` URLs and (for local documents) filesystem paths — into the
    /// `partition`; `base` resolves their URLs. Returns how many faces newly loaded; remote
    /// sources are left for [`load_remote_web_fonts`](Self::load_remote_web_fonts).
    pub(crate) fn load_local_web_fonts_from(
        &self,
        partition: &rustkit_layout::TopLevelSite,
        base: Option<&Url>,
        rules: &[rustkit_css::FontFaceRule],
    ) -> usize {
        let key_of = |rule: &rustkit_css::FontFaceRule| Self::font_key(partition, base, rule);
        self.lctx.font_loader.rule_order.set(partition, rules.iter().map(key_of).collect());
        let mut loaded = 0;
        for rule in rules {
            let key = key_of(rule);
            if self.lctx.font_loader.is_loaded_key(&key) || self.lctx.font_loader.is_failed(&key) {
                continue;
            }
            match resolve_font_source(base, &rule.src) {
                FontSource::Data(bytes) => match readable_font(bytes) {
                    Ok(bytes) => {
                        self.lctx.font_loader.insert_loaded(key, bytes);
                        loaded += 1;
                    }
                    Err(reason) => {
                        warn!(family = %rule.family, %reason, "@font-face: data font not loaded");
                        self.lctx.font_loader.mark_failed(key);
                    }
                },
                FontSource::File(path) => match std::fs::read(&path) {
                    Ok(bytes) => {
                        debug!(family = %rule.family, ?path, len = bytes.len(), "@font-face: loaded local font");
                        self.lctx.font_loader.insert_loaded(key, bytes);
                        loaded += 1;
                    }
                    Err(e) => {
                        warn!(family = %rule.family, ?path, ?e, "@font-face: could not read local font file");
                        self.lctx.font_loader.mark_failed(key);
                    }
                },
                FontSource::Remote(_) => {}
                FontSource::Blocked(reason) => {
                    warn!(family = %rule.family, src = %str_url_for_log(&rule.src), reason, "@font-face: source not loadable");
                    self.lctx.font_loader.mark_failed(key);
                }
            }
        }
        self.trim_web_fonts();
        loaded
    }

    /// Hold the faces no open view's document declares to the loader's budget.
    pub(crate) fn trim_web_fonts(&self) {
        if !self.lctx.font_loader.over_budget() {
            return;
        }
        let mut declared = std::collections::HashSet::new();
        for id in self.views.keys() {
            let site = self.font_site(*id);
            let base = self.views.get(id).and_then(|view| view.url.as_ref());
            declared.extend(self.view_font_face_rules(*id).iter().map(|rule| Self::font_key(&site, base, rule)));
        }
        self.lctx.font_loader.trim(&declared);
    }

    /// [`load_local_web_fonts_from`](Self::load_local_web_fonts_from) for a view's own document.
    pub(crate) fn load_local_web_fonts(&self, id: EngineViewId) -> usize {
        let base = self.views.get(&id).and_then(|v| v.url.clone());
        let rules = self.view_font_face_rules(id);
        let n = self.load_local_web_fonts_from(&self.font_site(id), base.as_ref(), &rules);
        if n > 0 {
            info!(?id, count = n, "Loaded local web fonts");
        }
        n
    }

    /// Filter `view_font_face_rules(id)` down to faces actually demanded by the document's CSS
    /// `font-family` declarations and text/CSS-`content` codepoints (`unicode-range`).
    pub(crate) fn demanded_font_face_rules(&self, id: EngineViewId) -> Vec<rustkit_css::FontFaceRule> {
        let rules = self.view_font_face_rules(id);
        let Some(view) = self.views.get(&id) else {
            return rules;
        };
        let Some(document) = view.document.as_ref() else {
            return rules;
        };
        let inline = self
            .lctx
            .inline_sheets(document, Some(&view.lay), self.config.javascript_enabled);
        let mut sheet_refs: Vec<&Stylesheet> = Vec::with_capacity(inline.len() + view.external_stylesheets.len());
        for (_, s) in &inline {
            sheet_refs.push(s.as_ref());
        }
        for s in view.external_stylesheets.iter() {
            sheet_refs.push(s);
        }
        crate::load_schedule::filter_demanded_font_faces(document.as_ref(), &sheet_refs, rules)
    }

    /// Spawn demanded remote `@font-face` fetches onto the background `rustkit-net` runtime into
    /// `view.live_fonts` so first paint and script execution never block on remote web fonts.
    pub(crate) fn start_live_remote_web_fonts(
        &mut self,
        id: EngineViewId,
        rules: Vec<rustkit_css::FontFaceRule>,
    ) -> usize {
        let base = self.views.get(&id).and_then(|v| v.url.clone());
        let partition = self.font_site(id);
        let deadline = self.subresource_deadline();
        let referrer = self.subresource_referrer(id);
        let inspector = self.views.get(&id).map(|v| v.inspector.clone());
        let loader = self.loader.clone();

        // Rules with one list of sources (a variable font, a face per weight) share its fetch.
        let mut targets: Vec<(Vec<rustkit_layout::FontCacheKey>, String, Vec<Url>)> = Vec::new();
        {
            let Some(view) = self.views.get_mut(&id) else {
                return 0;
            };
            for rule in rules {
                let key = Self::font_key(&partition, base.as_ref(), &rule);
                if self.lctx.font_loader.is_loaded_key(&key) || view.fonts_failed.borrow().contains(&key) {
                    continue;
                }
                if let FontSource::Remote(url) = resolve_font_source(base.as_ref(), &rule.src) {
                    if !view.fonts_in_flight.insert(key.clone()) {
                        continue;
                    }
                    let urls = remote_sources(base.as_ref(), url, &rule.more_src);
                    match targets.iter_mut().find(|(_, _, list)| *list == urls) {
                        Some((keys, _, _)) => keys.push(key),
                        None => targets.push((vec![key], rule.family, urls)),
                    }
                }
            }
        }
        let count = targets.len();
        if count == 0 {
            return 0;
        }
        let mut started: Vec<script_net::LiveFuture<FetchedFont>> = Vec::with_capacity(count);
        for (keys, family, urls) in targets {
            let loader = loader.clone();
            let referrer = referrer.clone();
            let inspector = inspector.clone();
            let family_for_task = family.clone();
            let keys_fallback = keys.clone();
            let work = async move {
                info!(%family_for_task, url = %url_for_log(&urls[0]), "Loading web font (async)");
                let load = fetch_first_font(&loader, &referrer, inspector.as_ref(), &urls, deadline);
                let outcome = tokio::time::timeout_at(deadline, load)
                    .await
                    .unwrap_or_else(|_| Err("Web font over the subresource budget".to_string()));
                (keys, family_for_task, outcome)
            };
            let fut: script_net::LiveFuture<_> = match script_net::spawn_on_net(work) {
                Ok(spawned) => Box::pin(async move {
                    spawned.await.unwrap_or_else(|| {
                        (keys_fallback, family, Err("web font task panicked".to_string()))
                    })
                }),
                Err(inline) => Box::pin(inline),
            };
            started.push(fut);
        }
        if let Some(view) = self.views.get_mut(&id) {
            view.live_fonts.extend(started);
        }
        count
    }

    /// Fetch the view's http(s)-sourced faces. Returns how many newly loaded.
    pub(crate) async fn load_remote_web_fonts(
        &self,
        id: EngineViewId,
        rules: Vec<rustkit_css::FontFaceRule>,
    ) -> usize {
        let Some(view) = self.views.get(&id) else {
            return 0;
        };
        let base = view.url.clone();
        let partition = self.font_site(id);
        let mut targets = Vec::new();
        for rule in rules {
            let key = Self::font_key(&partition, base.as_ref(), &rule);
            if self.lctx.font_loader.is_loaded_key(&key) || view.fonts_failed.borrow().contains(&key) {
                continue;
            }
            if let FontSource::Remote(url) = resolve_font_source(base.as_ref(), &rule.src) {
                let urls = remote_sources(base.as_ref(), url, &rule.more_src);
                targets.push((key, rule.family, urls));
            }
        }

        // Fetch concurrently. One at a time, YouTube's 135 declared faces
        // took 23s — most of the page's 31s and past the real-site board's
        // 30s LOADS budget. Collect in completion order to keep the slots busy,
        // then apply in declaration order (several faces can share a cache key).
        use futures::stream::{self, StreamExt};
        const MAX_IN_FLIGHT: usize = 16;
        let loader = &self.loader;
        let deadline = self.subresource_deadline();
        let referrer = self.subresource_referrer(id);
        let referrer = &referrer;
        let inspector = self.views.get(&id).map(|v| v.inspector.clone());
        let inspector = &inspector;
        let fetches = targets.into_iter().enumerate().map(|(index, (key, family, urls))| async move {
            info!(%family, url = %url_for_log(&urls[0]), "Loading web font");
            let load = fetch_first_font(loader, referrer, inspector.as_ref(), &urls, deadline);
            let outcome = tokio::time::timeout_at(deadline, load)
                .await
                .unwrap_or_else(|_| Err("Web font over the subresource budget".to_string()));
            (index, key, family, urls, outcome)
        });
        let mut fetched: Vec<_> = stream::iter(fetches)
            .buffer_unordered(MAX_IN_FLIGHT)
            .collect()
            .await;

        fetched.sort_unstable_by_key(|entry| entry.0);
        let mut loaded = 0;
        for (_, key, family, urls, outcome) in fetched {
            let url = &urls[0];
            match outcome.and_then(readable_font) {
                Ok(bytes) => {
                    self.lctx.font_loader.insert_loaded(key, bytes);
                    loaded += 1;
                }
                Err(reason) => {
                    warn!(%family, url = %url_for_log(url), %reason, "Web font not loaded");
                    view.fonts_failed.borrow_mut().insert(key);
                }
            }
        }
        self.trim_web_fonts();
        loaded
    }

}

/// A source as it is fetched, for a face's cache key: an address with a scheme as the URL parser writes it, a
/// relative one joined to `base`, and anything else (a `data:` URL, a path no base resolves) as written. Nothing
/// is decoded or read here.
fn source_address(base: Option<&Url>, src: &str) -> String {
    let src = src.trim();
    // `get`: the text need not be ASCII, and its fifth byte may be inside a letter.
    if src.get(..5).is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:")) {
        return src.to_string();
    }
    if let Some(url) = Url::parse(src).ok().filter(|url| url.scheme().len() > 1) {
        return url.into();
    }
    match base.filter(|base| matches!(base.scheme(), "http" | "https" | "file")).and_then(|base| base.join(src).ok()) {
        Some(url) => url.into(),
        None => src.to_string(),
    }
}

/// The addresses to fetch a rule's font from, in the rule's order: its first source, then those of the sources
/// after it that the network can fetch.
fn remote_sources(base: Option<&Url>, first: Url, more: &[String]) -> Vec<Url> {
    let more = more.iter().filter_map(|src| match resolve_font_source(base, src) {
        FontSource::Remote(url) => Some(url),
        _ => None,
    });
    std::iter::once(first).chain(more).collect()
}

/// One font file from the network.
async fn fetch_font(
    loader: &ResourceLoader,
    referrer: &SubresourceReferrer,
    inspector: Option<&Arc<Inspector>>,
    url: &Url,
    deadline: tokio::time::Instant,
) -> Result<Vec<u8>, String> {
    let guard = inspector
        .and_then(|i| i.begin_request(url, "GET", ResourceType::Font, Some("css")))
        .map(|g| g.over_budget_at(deadline, "subresource budget spent"));
    match loader.fetch(referrer.get_for(url.clone(), RequestDestination::Font)).await {
        Ok(response) if response.ok() => {
            let received = guard.map(|g| g.received(&response));
            match response.bytes().await {
                Ok(bytes) => {
                    if let Some(received) = received {
                        received.read(bytes.len());
                    }
                    Ok(bytes.to_vec())
                }
                Err(e) => {
                    if let Some(received) = received {
                        received.fail(FailureStage::Connect, "body cut off");
                    }
                    Err(format!("Failed to read web font body: {e:?}"))
                }
            }
        }
        Ok(response) => {
            if let Some(guard) = guard {
                guard.received(&response).unread();
            }
            Err(format!("Failed to fetch web font: status {}", response.status))
        }
        Err(e) => {
            inspector::fail_net(guard, &e);
            Err(format!("Failed to fetch web font: {e:?}"))
        }
    }
}

/// The first of `urls` that answers with a font (CSS Fonts 4 §4.3: a source that can not be loaded, or that is
/// no font, gives way to the next in the list). When none does, why the first did not.
async fn fetch_first_font(
    loader: &ResourceLoader,
    referrer: &SubresourceReferrer,
    inspector: Option<&Arc<Inspector>>,
    urls: &[Url],
    deadline: tokio::time::Instant,
) -> Result<Vec<u8>, String> {
    let mut first_failure = None;
    for url in urls {
        match fetch_font(loader, referrer, inspector, url, deadline).await.and_then(readable_font) {
            Ok(bytes) => return Ok(bytes),
            Err(reason) => {
                debug!(url = %url_for_log(url), %reason, "A font source gave no font");
                first_failure.get_or_insert(reason);
            }
        }
    }
    Err(first_failure.unwrap_or_else(|| "No source to fetch".to_string()))
}

/// `bytes`, if they are a font: an address can answer 200 with a page that says it is not there.
pub(crate) fn readable_font(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    match rustkit_layout::webfonts::inspect(&bytes) {
        Ok(_) => Ok(bytes),
        Err(reason) => Err(format!("Not a font: {reason:?}")),
    }
}

impl layout_ctx::LayoutCtx {
    /// Point the text stack at ONE partition's faces. Called before every
    /// layout and paint of a view, so a view only ever sees its own site's
    /// fonts — the registry is a slot the engine swaps, not a shared cache.
    pub(crate) fn install_web_fonts_for(&self, partition: &rustkit_layout::TopLevelSite) {
        let faces = self.font_loader.faces_for(partition);
        // The tag names the installed set, with the version of the order the rules are in.
        let set = self.font_loader.set_version(partition);
        let tag = format!("{}#{set:?}#{}", partition.as_str(), self.font_loader.rule_order.version());
        let accepted = rustkit_layout::webfonts::install(&tag, &faces);
        if accepted < faces.len() {
            debug!(
                partition = partition.as_str(),
                rejected = faces.len() - accepted,
                "web font face(s) rejected by the platform (unsupported container or bad data)"
            );
        }
    }
}


impl layout_ctx::LayoutCtx {
    /// Which faces are loaded in the partition of the view being built (the opaque one
    /// for a view-less build).
    pub(crate) fn web_font_set(&self) -> (usize, u64) {
        let site = self.building.borrow().as_ref().map_or_else(rustkit_layout::TopLevelSite::opaque, |b| b.font_site.clone());
        self.font_loader.set_version(&site)
    }
}

impl Engine {

    pub(crate) fn install_web_fonts(&self, id: EngineViewId) {
        self.lctx.install_web_fonts_for(&self.font_site(id));
        // ROOT-REM (R1 nit 2 on #1408): `rem` is per thread too. The frames that paint over boxes
        // already laid out (an animation frame, an element scroll) and the glyph raster come here
        // without a layout, after another view's layout set its own `rem`.
        if let Some(view) = self.views.get(&id) {
            install_view_root_font(&view.lay);
        }
    }

}

impl layout_ctx::LayoutCtx {
    /// Extract CSS variables from :root rules.
    pub(crate) fn extract_css_variables(&self, stylesheets: &[Stylesheet]) -> HashMap<String, String> {
        let mut variables = HashMap::new();

        for stylesheet in stylesheets {
            for rule in &stylesheet.rules {
                // Not per element: an `@container` rule's custom properties
                // would reach every element, inside the container or not.
                if !rule.container.is_empty() {
                    continue;
                }
                // Custom properties are collected document-wide, from rules
                // that select the root element. A selector list counts when
                // any of its items is `:root` or `html`: facebook declares
                // its whole palette on `:root, .__fb-light-mode:root,
                // .__fb-light-mode`, which an exact `== ":root"` test skipped.
                if selects_the_root(&rule.selector) {
                    for decl in &rule.declarations {
                        // CSS custom properties start with --
                        if decl.property.starts_with("--") {
                            // Extract the string value from PropertyValue
                            let value_str = match &decl.value {
                                rustkit_css::PropertyValue::Specified(s) => s.clone(),
                                rustkit_css::PropertyValue::Inherit => "inherit".to_string(),
                                rustkit_css::PropertyValue::Initial => "initial".to_string(),
                            };
                            variables.insert(decl.property.clone(), value_str);
                        }
                    }
                }
            }
        }

        debug!(count = variables.len(), "Extracted CSS variables");
        variables
    }

    /// Resolve CSS variable references in a value.
    ///
    /// Substitution is recursive (a variable's value may itself use `var()`)
    /// and cycle-safe: a variable that is already being resolved higher up
    /// the chain is treated as missing, so its `var()` falls back (CSS
    /// Variables 1 §2.3, cycles make the property invalid at computed-value
    /// time). The previous loop re-scanned its own output, so a
    /// self-reference such as carvana.com's
    /// `--spacing-xs: var(--spacing-xs, .125rem)` substituted forever and hung
    /// the first style pass. Fallbacks are delimited by balanced parentheses,
    /// and the expanded length is capped so fan-out chains cannot grow without
    /// bound.
    /// `resolve_css_variables`, or `None` when the value is invalid at
    /// computed-value time: a `var()` whose variable is unset, invalid or in
    /// a cycle, with no fallback (CSS Variables 1 §3).
    pub(crate) fn resolve_css_variables_or_invalid(
        &self,
        value: &str,
        css_vars: &dyn VarSource,
    ) -> Option<String> {
        if next_var(value).is_none() {
            return Some(resolve_light_dark(value.to_string()));
        }
        let mut invalid = false;
        let out = substitute_css_vars(value, css_vars, None, &mut invalid);
        (!invalid).then(|| resolve_light_dark(out))
    }

    /// A variable can exist but substitute an invalid size, including
    /// the empty token stream. That declaration still wins and resets the
    /// size. Leave literal values to the ordinary parser and defer ch to
    /// the font-aware pass.
    pub(crate) fn resolve_declaration(&self, name: &str, raw: &str, vars: &dyn VarSource) -> Option<String> {
        let value = self.resolve_css_variables_or_invalid(raw, vars)?;
        if matches!(name, "width" | "height" | "inline-size" | "block-size")
            && next_var(raw).is_some()
            && !has_ch_unit(&value)
            && parse_size_length(value.trim()).is_none()
            && !value.trim().eq_ignore_ascii_case("inherit")
            && !(matches!(name, "width" | "inline-size") && is_width_keyword(value.trim()))
        {
            return None;
        }
        Some(value)
    }

    /// A declaration invalid at computed-value time computes as `unset`
    /// (CSS Variables 1 §3): the parent's value for an inherited property,
    /// the initial value otherwise. It still wins the cascade, so an
    /// earlier `width: 50px` does not survive `width: var(--missing)`.
    pub(crate) fn apply_invalid_at_computed_value_time(
        &self,
        style: &mut ComputedStyle,
        parent: Option<&ComputedStyle>,
        property: &str,
    ) {
        let keyword = if is_inherited_property(property) { "inherit" } else { "initial" };
        self.apply_cascaded(style, parent, property, keyword);
    }

    pub(crate) fn resolve_css_variables(&self, value: &str, css_vars: &dyn VarSource) -> String {
        if next_var(value).is_none() {
            return resolve_light_dark(value.to_string());
        }
        resolve_light_dark(substitute_css_vars(value, css_vars, None, &mut false))
    }
}

#[cfg(test)]
impl Engine {
    pub(crate) fn element_custom_properties(
        inherited: &Arc<CustomProperties>,
        declared: &[(&str, Option<&str>)],
    ) -> Arc<CustomProperties> {
        custom_properties::resolve(inherited, declared, None)
    }
}
