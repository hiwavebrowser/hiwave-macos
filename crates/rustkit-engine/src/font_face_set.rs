//! `document.fonts`, the engine's side: which `@font-face` rules the document has and where each is in its
//! loading, which of them a `font` shorthand uses, and the fetch of a face script asked for.
//!
//! The rules are those of the view's last build (its prepared sheets, in the cascade's order), so a sheet
//! added, removed or disabled shows after the next build. A face's state is read from where the engine keeps
//! it: the font loader (loaded), the view's fetches in flight (loading) and its failures (error). A load script
//! asks for is the engine's own fetch, started the way a late font's is; nothing is fetched that no script
//! and no text asked for.

use super::*;
use rustkit_bindings::{FontFaceInfo, FontFaceStatus};
use rustkit_layout::webfonts::{covers, matched_faces, parse_unicode_range, WebFontFace};
use std::collections::{HashMap, HashSet};

/// One rule as the set holds it.
struct Face {
    id: u32,
    key: rustkit_layout::FontCacheKey,
    rule: rustkit_css::FontFaceRule,
}

/// What a view's `document.fonts` was last built from.
#[derive(Default)]
pub(crate) struct FontFaceSet {
    /// The sheets `faces` was read from: those of the view's last build.
    sheets: std::rc::Weak<Vec<Stylesheet>>,
    faces: Vec<Face>,
    /// A face keeps its number for as long as the document lives, whichever sheets hold its rule.
    ids: HashMap<rustkit_layout::FontCacheKey, u32>,
    /// Faces script asked for that have no source the engine can fetch: they read `error`.
    refused: HashSet<u32>,
    /// What the states script was last given were read from; `None` before the first time.
    published: Option<Stamp>,
    /// How many times the faces and their states were put together for script.
    pub(crate) builds: u64,
}

/// Everything a face's state is read from, as numbers that move when it does: the sheets the rules are of, the
/// loader's faces of the site (`FontLoader::set_version`) and its failures, and how many of the view's faces
/// are being fetched, have failed, or were refused. A fetch that ends moves one of the other counts as it
/// leaves the ones in flight, so equal stamps are equal states.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    sheets: usize,
    loaded: (usize, u64),
    loader_failed: usize,
    in_flight: usize,
    failed: usize,
    refused: usize,
}

fn style_word(style: rustkit_css::FontStyle) -> &'static str {
    match style {
        rustkit_css::FontStyle::Normal => "normal",
        rustkit_css::FontStyle::Italic => "italic",
        rustkit_css::FontStyle::Oblique => "oblique",
    }
}

fn info(face: &Face, status: FontFaceStatus) -> FontFaceInfo {
    let rule = &face.rule;
    FontFaceInfo {
        id: face.id,
        family: rule.family.clone(),
        style: style_word(rule.style).to_string(),
        weight: match rule.weights {
            None => "normal".to_string(),
            Some((low, high)) if low == high => low.to_string(),
            Some((low, high)) => format!("{low} {high}"),
        },
        stretch: match rule.stretches {
            None => "normal".to_string(),
            Some((low, high)) if low == high => format!("{}%", low as f32 / 100.0),
            Some((low, high)) => format!("{}% {}%", low as f32 / 100.0, high as f32 / 100.0),
        },
        unicode_range: rule.unicode_range.clone().unwrap_or_else(|| "U+0-10FFFF".to_string()),
        display: match rule.display {
            rustkit_css::FontDisplayValue::Auto => "auto",
            rustkit_css::FontDisplayValue::Block => "block",
            rustkit_css::FontDisplayValue::Swap => "swap",
            rustkit_css::FontDisplayValue::Fallback => "fallback",
            rustkit_css::FontDisplayValue::Optional => "optional",
        }
        .to_string(),
        status,
    }
}

/// The families of a shorthand's family list, in order: split at the commas outside quotes, unquoted.
fn families(list: &str) -> Vec<String> {
    let (mut out, mut current, mut quote) = (Vec::new(), String::new(), None::<char>);
    for c in list.chars() {
        match c {
            '"' | '\'' if quote == Some(c) => quote = None,
            '"' | '\'' if quote.is_none() => quote = Some(c),
            ',' if quote.is_none() => out.push(std::mem::take(&mut current)),
            _ => current.push(c),
        }
    }
    out.push(current);
    out.iter().map(|f| f.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|f| !f.is_empty()).collect()
}

/// One weight as a descriptor words it: a number, `normal` or `bold`.
fn weight_of(word: &str) -> Option<u16> {
    match word.to_ascii_lowercase().as_str() {
        "normal" => Some(400),
        "bold" => Some(700),
        number => number.parse::<f32>().ok().filter(|n| (1.0..=1000.0).contains(n)).map(|n| n.round() as u16),
    }
}

/// One width as a descriptor or a shorthand words it, in percent: `75%`, or a keyword.
fn stretch_of(word: &str) -> Option<f32> {
    Some(match word.to_ascii_lowercase().as_str() {
        "ultra-condensed" => 50.0,
        "extra-condensed" => 62.5,
        "condensed" => 75.0,
        "semi-condensed" => 87.5,
        "normal" => 100.0,
        "semi-expanded" => 112.5,
        "expanded" => 125.0,
        "extra-expanded" => 150.0,
        "ultra-expanded" => 200.0,
        percent => percent.strip_suffix('%')?.parse::<f32>().ok().filter(|p| *p >= 0.0 && p.is_finite())?,
    })
}

/// The one or two values of a descriptor (`400`, `100 900`), low end first; `None` when it names none.
fn range_of<T: PartialOrd + Copy>(text: &str, one: impl Fn(&str) -> Option<T>) -> Option<(T, T)> {
    let mut words = text.split_whitespace().filter_map(one);
    match (words.next(), words.next()) {
        (Some(a), Some(b)) if b < a => Some((b, a)),
        (Some(a), Some(b)) => Some((a, b)),
        (Some(a), None) => Some((a, a)),
        _ => None,
    }
}

/// A face as the text shaper matches one ([`matched_faces`]), from the descriptors script reads: a rule's as the
/// engine wrote them (`info`), or the ones script gave a face it made.
fn as_matched(face: &FontFaceInfo) -> WebFontFace {
    let weights = range_of(&face.weight, weight_of);
    WebFontFace {
        family: face.family.clone(),
        weight: weights.map_or(400, |(low, _)| low),
        weights,
        stretches: range_of(&face.stretch, stretch_of).map(|(low, high)| ((low * 100.0).round() as u32, (high * 100.0).round() as u32)),
        variations: Vec::new(),
        italic: !face.style.trim().eq_ignore_ascii_case("normal"),
        data: Default::default(),
        unicode_range: parse_unicode_range(&face.unicode_range),
    }
}

/// [`rustkit_bindings::FontMatcher`]: the faces `font` uses for `text`. For each family of the shorthand, in
/// its order, the faces of that family the text shaper would draw in the weight, style and width asked
/// ([`matched_faces`]: what `load()` waits for is what the text then uses) whose range holds a character of the
/// text, in the set's order.
pub(crate) fn match_faces(faces: &[FontFaceInfo], font: &str, text: &str) -> Option<Vec<usize>> {
    // A system font is a shorthand, and names no family of the document.
    if matches!(
        font.trim().to_ascii_lowercase().as_str(),
        "caption" | "icon" | "menu" | "message-box" | "small-caption" | "status-bar"
    ) {
        return Some(Vec::new());
    }
    // `larger` and `smaller` are sizes (of the parent's), which the shorthand's reader has no use for.
    let relative = |word: &str| word.eq_ignore_ascii_case("larger") || word.eq_ignore_ascii_case("smaller");
    let sized: Vec<&str> = font.split_whitespace().map(|word| if relative(word) { "medium" } else { word }).collect();
    let shorthand = split_font_shorthand(&sized.join(" "))?;
    let (mut italic, mut weight, mut stretch) = (false, 400u16, 100.0f32);
    for word in &shorthand.prefix {
        match word.to_ascii_lowercase().as_str() {
            "italic" | "oblique" => italic = true,
            // Of the parent's weight, which for the set is normal.
            "bolder" => weight = 700,
            "lighter" => weight = 100,
            "normal" => {}
            word => match (weight_of(word), stretch_of(word)) {
                (Some(asked), _) => weight = asked,
                (None, Some(asked)) => stretch = asked,
                (None, None) => {}
            },
        }
    }
    let mut found = Vec::new();
    for family in families(&shorthand.family) {
        let of_family: Vec<usize> =
            (0..faces.len()).filter(|&i| faces[i].family.trim().eq_ignore_ascii_case(&family)).collect();
        let described: Vec<WebFontFace> = of_family.iter().map(|&i| as_matched(&faces[i])).collect();
        let mut best = matched_faces(&described, (weight, italic, stretch));
        best.sort_unstable();
        for at in best {
            let used = text.chars().any(|c| covers(&described[at].unicode_range, c));
            if used && !found.contains(&of_family[at]) {
                found.push(of_family[at]);
            }
        }
    }
    Some(found)
}

impl Engine {
    /// Read the view's `@font-face` rules again when its sheets are not the ones they were read from. `false`
    /// while the view has not been built.
    fn refresh_font_face_rules(&mut self, id: EngineViewId) -> bool {
        let partition = self.font_site(id);
        let Some(view) = self.views.get_mut(&id) else { return false };
        let base = view.url.clone();
        let Some(sheets) = view.lay.prepared_sheets.borrow().as_ref().map(|p| p.sheets.clone()) else {
            return false;
        };
        let set = &mut view.font_face_set;
        if std::ptr::eq(set.sheets.as_ptr(), Rc::as_ptr(&sheets)) {
            return true;
        }
        set.sheets = Rc::downgrade(&sheets);
        set.faces.clear();
        let mut seen = HashSet::new();
        for rule in sheets.iter().flat_map(Stylesheet::font_face_rules) {
            // The key the fetch and the cache use (`font_key`): the descriptors and every source.
            let key = Self::font_key(&partition, base.as_ref(), &rule);
            // Two rules that say the same are one face.
            if !seen.insert(key.clone()) {
                continue;
            }
            let next = set.ids.len() as u32 + 1;
            let id = *set.ids.entry(key.clone()).or_insert(next);
            set.faces.push(Face { id, key, rule });
        }
        true
    }

    /// Start the fetch of each face script asked to load (`document.fonts.load`, `FontFace.load`). A face with
    /// nothing the network can fetch was loaded, or not, when its sheet arrived; one that can not be fetched at
    /// all reads `error` from now on.
    /// Whether script had asked for any.
    fn start_asked_font_faces(&mut self, id: EngineViewId) -> bool {
        let asked = match self.views.get(&id).and_then(|v| v.doc.bindings.as_ref().filter(|_| !v.doc.script_retired)) {
            Some(bindings) => bindings.take_font_loads(),
            None => return false,
        };
        if asked.is_empty() || !self.refresh_font_face_rules(id) {
            return false;
        }
        let Some(view) = self.views.get(&id) else { return false };
        let wanted: Vec<(u32, rustkit_layout::FontCacheKey, rustkit_css::FontFaceRule)> = view
            .font_face_set
            .faces
            .iter()
            .filter(|f| asked.contains(&f.id))
            .map(|f| (f.id, f.key.clone(), f.rule.clone()))
            .collect();
        self.start_live_remote_web_fonts(id, wanted.iter().map(|(_, _, rule)| rule.clone()).collect());
        let loader = &self.lctx.font_loader;
        let Some(view) = self.views.get_mut(&id) else { return true };
        for (face, key, _) in wanted {
            let known = loader.is_loaded_key(&key)
                || loader.is_failed(&key)
                || view.fonts_in_flight.contains(&key)
                || view.fonts_failed.get_mut().contains(&key);
            if !known {
                view.font_face_set.refused.insert(face);
            }
        }
        true
    }

    /// Give `bindings` the view's `@font-face` rules and where each is in its loading, when what they are read
    /// from is not what it was when they were last given ([`Stamp`]): an idle page costs a few counts here, on
    /// a turn and on a script task alike. Runs no script.
    pub(crate) fn publish_font_face_states(&mut self, id: EngineViewId, bindings: &DomBindings) {
        if !self.refresh_font_face_rules(id) {
            return;
        }
        let partition = self.font_site(id);
        let loader = &self.lctx.font_loader;
        let Some(view) = self.views.get_mut(&id) else { return };
        let view = &mut **view;
        let stamp = Stamp {
            sheets: view.font_face_set.sheets.as_ptr() as usize,
            loaded: loader.set_version(&partition),
            loader_failed: loader.failed_count(),
            in_flight: view.fonts_in_flight.len(),
            failed: view.fonts_failed.get_mut().len(),
            refused: view.font_face_set.refused.len(),
        };
        // Bindings that were never given the faces (a new document's) get them whatever the stamp says.
        if view.font_face_set.published == Some(stamp) && bindings.font_faces_published() {
            return;
        }
        view.font_face_set.published = Some(stamp);
        view.font_face_set.builds += 1;
        let failed = view.fonts_failed.get_mut();
        let faces: Vec<FontFaceInfo> = view
            .font_face_set
            .faces
            .iter()
            .map(|face| {
                let status = if loader.is_loaded_key(&face.key) {
                    FontFaceStatus::Loaded
                } else if view.fonts_in_flight.contains(&face.key) {
                    FontFaceStatus::Loading
                } else if failed.contains(&face.key) || loader.is_failed(&face.key) || view.font_face_set.refused.contains(&face.id) {
                    FontFaceStatus::Error
                } else {
                    FontFaceStatus::Unloaded
                };
                info(face, status)
            })
            .collect();
        bindings.set_font_faces(faces);
    }

    /// Tell the view's script which `@font-face` rules the document has and where each is in its loading, when
    /// that is not what it was last told. Whether script wrote to the document in answer.
    fn tell_font_faces(&mut self, id: EngineViewId) -> bool {
        let Some(bindings) = self.views.get_mut(&id).and_then(|v| v.bindings.take()) else { return false };
        self.publish_font_face_states(id, &bindings);
        let retired = self.views.get(&id).is_none_or(|v| v.script_retired);
        let (mut told, mut panicked) = (false, false);
        if !retired && bindings.font_faces_untold() {
            told = true;
            // What a reaction measures is the layout the loaded face gave (`settle_live_fonts` came first).
            self.publish_script_layout(id, &bindings);
            let (caught, _) = with_script_js(&bindings, || {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| bindings.fire_font_face_updates()))
            });
            match caught {
                Ok(Ok(())) => {}
                Ok(Err(e)) => debug!(?id, error = %e, "document.fonts update failed"),
                Err(_) => panicked = true,
            }
        }
        let Some(view) = self.views.get_mut(&id) else { return false };
        view.bindings = Some(bindings);
        if panicked {
            warn!(?id, "A document.fonts listener's turn panicked; the view's script is retired");
            view.script_retired = true;
        }
        // No script ran: nothing of its to flush, and the turn's other steps keep their own flushes.
        if !told {
            return false;
        }
        match self.flush_script_dom_writes(id, Some(RelayoutCause::Other("font_face_set"))) {
            Ok(wrote) => wrote,
            Err(e) => {
                debug!(?id, error = %e, "relayout after document.fonts listeners failed");
                false
            }
        }
    }

    /// One turn's work for `document.fonts`: take what script asked to load, tell script what changed, and take
    /// what its listeners and promise reactions asked for in answer, so a face asked for there is not left to a
    /// turn nothing may start. Whether the view was laid out again.
    pub(crate) fn settle_font_face_set(&mut self, id: EngineViewId) -> bool {
        self.start_asked_font_faces(id);
        let mut relaid_out = self.tell_font_faces(id);
        // Nothing asked in answer: nothing more to start or to tell on this turn.
        if self.start_asked_font_faces(id) {
            relaid_out |= self.tell_font_faces(id);
        }
        relaid_out
    }
}
