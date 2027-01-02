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
    /// How many times the faces and their states were put together for script.
    pub(crate) builds: u64,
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

/// The weights a face's `weight` text declares, low end first.
fn declared_weights(weight: &str) -> (u16, u16) {
    let mut words = weight.split_whitespace().filter_map(|w| w.parse::<u16>().ok());
    match (words.next(), words.next()) {
        (Some(low), Some(high)) => (low.min(high), low.max(high)),
        (Some(one), None) => (one, one),
        _ => (400, 400),
    }
}

/// How far a face of these weights is from the weight asked, by the order CSS Fonts 4 §5.2 tries them in: the
/// smaller, the earlier tried.
fn weight_rank(asked: u16, (low, high): (u16, u16)) -> u32 {
    if (low..=high).contains(&asked) {
        return 0;
    }
    let (below, above) = (high < asked, low > asked);
    let distance = u32::from(if below { asked - high } else { low - asked });
    // Which side is tried first: up to 500 for a weight of 400 to 500, lighter for a lighter one, bolder for a
    // bolder one.
    let first = if (400..=500).contains(&asked) {
        above && low <= 500
    } else if asked < 400 {
        below
    } else {
        above
    };
    if first {
        1 + distance
    } else {
        2000 + distance
    }
}

fn style_rank(italic: bool, style: &str) -> u32 {
    match (italic, style) {
        (true, "italic") | (false, "normal") => 0,
        (_, "oblique") => 1,
        _ => 2,
    }
}

/// [`rustkit_bindings::FontMatcher`]: the faces `font` uses for `text`. For each family of the shorthand, in
/// its order, the faces of that family nearest in style and weight whose range holds a character of the text.
pub(crate) fn match_faces(faces: &[FontFaceInfo], font: &str, text: &str) -> Option<Vec<usize>> {
    let shorthand = split_font_shorthand(font)?;
    let (mut italic, mut weight) = (false, 400u16);
    for word in &shorthand.prefix {
        match word.to_ascii_lowercase().as_str() {
            "italic" | "oblique" => italic = true,
            "bold" | "bolder" => weight = 700,
            "lighter" => weight = 300,
            number => {
                if let Ok(n) = number.parse::<f32>() {
                    weight = n.clamp(1.0, 1000.0).round() as u16;
                }
            }
        }
    }
    let mut found = Vec::new();
    for family in families(&shorthand.family) {
        let of_family: Vec<usize> =
            (0..faces.len()).filter(|&i| faces[i].family.eq_ignore_ascii_case(&family)).collect();
        let rank = |i: usize| (style_rank(italic, &faces[i].style), weight_rank(weight, declared_weights(&faces[i].weight)));
        let Some(best) = of_family.iter().map(|&i| rank(i)).min() else { continue };
        for i in of_family {
            let ranges = rustkit_layout::webfonts::parse_unicode_range(&faces[i].unicode_range);
            let used = text.chars().any(|c| rustkit_layout::webfonts::covers(&ranges, c));
            if rank(i) == best && used && !found.contains(&i) {
                found.push(i);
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
        let Some(sheets) = view.lay.prepared_sheets.borrow().as_ref().map(|p| p.sheets.clone()) else {
            return false;
        };
        let set = &mut view.font_face_set;
        if std::ptr::eq(set.sheets.as_ptr(), Rc::as_ptr(&sheets)) {
            return true;
        }
        set.sheets = Rc::downgrade(&sheets);
        set.faces.clear();
        for rule in sheets.iter().flat_map(Stylesheet::font_face_rules) {
            let key = rustkit_layout::FontCacheKey::new(partition.clone(), &Self::layout_font_face(&rule));
            // Two rules that say the same are one face.
            if set.faces.iter().any(|f| f.key == key) {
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
    fn start_asked_font_faces(&mut self, id: EngineViewId) {
        let asked = match self.views.get(&id).and_then(|v| v.doc.bindings.as_ref().filter(|_| !v.doc.script_retired)) {
            Some(bindings) => bindings.take_font_loads(),
            None => return,
        };
        if asked.is_empty() || !self.refresh_font_face_rules(id) {
            return;
        }
        let Some(view) = self.views.get(&id) else { return };
        let wanted: Vec<(u32, rustkit_layout::FontCacheKey, rustkit_css::FontFaceRule)> = view
            .font_face_set
            .faces
            .iter()
            .filter(|f| asked.contains(&f.id))
            .map(|f| (f.id, f.key.clone(), f.rule.clone()))
            .collect();
        self.start_live_remote_web_fonts(id, wanted.iter().map(|(_, _, rule)| rule.clone()).collect());
        let loader = &self.lctx.font_loader;
        let Some(view) = self.views.get_mut(&id) else { return };
        for (face, key, _) in wanted {
            let known = loader.is_loaded_key(&key)
                || loader.is_failed(&key)
                || view.fonts_in_flight.contains(&key)
                || view.fonts_failed.get_mut().contains(&key);
            if !known {
                view.font_face_set.refused.insert(face);
            }
        }
    }

    /// Give `bindings` the view's `@font-face` rules and where each is in its loading. Runs no script.
    pub(crate) fn publish_font_face_states(&mut self, id: EngineViewId, bindings: &DomBindings) {
        if !self.refresh_font_face_rules(id) {
            return;
        }
        let loader = &self.lctx.font_loader;
        let Some(view) = self.views.get_mut(&id) else { return };
        let view = &mut **view;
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
        self.start_asked_font_faces(id);
        relaid_out |= self.tell_font_faces(id);
        relaid_out
    }
}
