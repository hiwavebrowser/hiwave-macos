//! Remote web fonts a page comes to need after its load: text a script adds in another
//! `unicode-range`, a rule in a sheet a script adds. The load asks for what the document holds
//! then; after a layout this asks for what the laid-out text would be drawn in and nothing has
//! fetched. The answers are Chrome 148's (`tools/parity_oracle/late_fonts_cases.json`).
//!
//! The boxes are looked at only while the page's sheets declare a remote face nothing asked for,
//! and at most once per relayout. Text without a box asks for nothing.

use super::*;
use rustkit_css::FontFaceRule;
use rustkit_layout::webfonts::{matched_faces, WebFontFace};
use rustkit_layout::{BoxType, FontCacheKey, FormControlType, LayoutBox};

/// What the last look over a view's boxes left.
#[derive(Default)]
pub(crate) struct LateFonts {
    /// The sheets `families` was read from: those of the view's last build.
    sheets: std::rc::Weak<Vec<Stylesheet>>,
    /// Every family the document declares, by lowercase name. Empty when no face is `Missing`.
    families: HashMap<String, Family>,
    /// `RelayoutStats::relayouts` at the last look.
    looked_at: Option<u32>,
    /// How many times the boxes were looked at.
    pub(crate) looks: u32,
}

/// A family's faces in the order declared, with each one's rule and state beside it.
#[derive(Default)]
struct Family {
    faces: Vec<WebFontFace>,
    rules: Vec<(FontFaceRule, State)>,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    /// Loaded, or on its way.
    There,
    Failed,
    /// Nothing asked for it yet.
    Missing,
}

/// The faces text of one style is drawn from, in the order they are tried, and the characters
/// some `Missing` one of them covers, sorted and apart.
struct Tried<'a> {
    faces: Vec<(&'a str, usize)>,
    open: Vec<(u32, u32)>,
}

impl LateFonts {
    /// Whether some face is still to be asked for.
    fn any_missing(&self) -> bool {
        self.families.values().any(|f| f.rules.iter().any(|(_, state)| *state == State::Missing))
    }

    fn tried(&self, list: &str, asked: (u16, bool, f32)) -> Tried<'_> {
        let mut faces = Vec::new();
        for name in list.split(',') {
            if let Some((name, family)) = self.families.get_key_value(&load_schedule::normalize_family(name)) {
                faces.extend(matched_faces(&family.faces, asked).into_iter().map(|i| (name.as_str(), i)));
            }
        }
        let missing = faces.iter().filter(|(name, i)| self.families[*name].rules[*i].1 == State::Missing);
        let mut open: Vec<(u32, u32)> = missing
            .flat_map(|(name, i)| match self.families[*name].faces[*i].unicode_range.as_slice() {
                [] => vec![(0, u32::MAX)],
                ranges => ranges.to_vec(),
            })
            .collect();
        open.sort_unstable();
        open.dedup_by(|next, kept| {
            let joins = next.0 <= kept.1;
            if joins {
                kept.1 = kept.1.max(next.1);
            }
            joins
        });
        Tried { faces, open }
    }

    /// The `Missing` faces the text under `root` would be drawn from.
    fn wanted(&self, root: &LayoutBox) -> HashSet<(String, usize)> {
        let mut wanted = HashSet::new();
        let mut styles: HashMap<(&str, u16, bool), Tried> = HashMap::new();
        let mut boxes = vec![root];
        while let Some(b) = boxes.pop() {
            boxes.extend(&b.children);
            let texts: [&str; 2] = match &b.box_type {
                BoxType::Text(text) => [text, ""],
                BoxType::FormControl(FormControlType::TextInput { value, placeholder, .. })
                | BoxType::FormControl(FormControlType::TextArea { value, placeholder, .. }) => [value, placeholder],
                BoxType::FormControl(FormControlType::Button { label, .. }) => [label, ""],
                _ => continue,
            };
            let (weight, italic) = (b.style.font_weight.0, b.style.font_style != rustkit_css::FontStyle::Normal);
            // The options (`font-stretch`) are part of `font_family`.
            let tried = styles.entry((&b.style.font_family, weight, italic)).or_insert_with(|| {
                self.tried(b.style.font_families(), (weight, italic, b.style.font_options().stretch))
            });
            if tried.open.is_empty() {
                continue;
            }
            for ch in texts.iter().flat_map(|text| text.chars()) {
                let at = tried.open.partition_point(|&(_, high)| high < ch as u32);
                if !tried.open.get(at).is_some_and(|&(low, _)| low <= ch as u32) {
                    continue;
                }
                // The first face that covers the character, a failed one passed over.
                let face = tried.faces.iter().find(|(name, i)| {
                    let family = &self.families[*name];
                    family.rules[*i].1 != State::Failed && family.faces[*i].covers(ch)
                });
                if let Some((name, i)) = face {
                    if self.families[*name].rules[*i].1 == State::Missing && !wanted.contains(&(name.to_string(), *i)) {
                        wanted.insert((name.to_string(), *i));
                    }
                }
            }
        }
        wanted
    }
}

impl Engine {
    /// Ask for the remote faces view `id`'s laid-out text needs and nothing has fetched. Whether
    /// it was laid out again, for a font a new sheet carries in itself.
    pub(crate) fn ask_for_late_fonts(&mut self, id: EngineViewId) -> bool {
        let Some(view) = self.views.get_mut(&id) else {
            return false;
        };
        let Some(sheets) = view.lay.prepared_sheets.borrow().as_ref().map(|p| p.sheets.clone()) else {
            return false;
        };
        let mut late = std::mem::take(&mut view.late_fonts);
        let mut relaid_out = false;
        if !std::ptr::eq(late.sheets.as_ptr(), Rc::as_ptr(&sheets)) {
            let rules: Vec<_> = sheets.iter().flat_map(Stylesheet::font_face_rules).collect();
            if !rules.is_empty() && self.load_local_web_fonts(id) > 0 {
                relaid_out = self.relayout_for(id, RelayoutCause::FontLoaded).is_ok();
            }
            let families = self.declared_families(id, rules);
            late = LateFonts { sheets: Rc::downgrade(&sheets), families, looks: late.looks, looked_at: None };
            if !late.any_missing() {
                late.families.clear();
            }
        }
        let Some(view) = self.views.get(&id) else {
            return false;
        };
        let relayouts = Some(view.relayout_stats.relayouts);
        if !late.families.is_empty() && late.looked_at != relayouts {
            late.looked_at = relayouts;
            late.looks += 1;
            let wanted = view.layout.as_ref().map(|root| late.wanted(root)).unwrap_or_default();
            let mut rules = Vec::new();
            for (name, i) in wanted {
                if let Some((rule, state)) = late.families.get_mut(&name).and_then(|f| f.rules.get_mut(i)) {
                    *state = State::There;
                    rules.push(rule.clone());
                }
            }
            if !rules.is_empty() {
                self.start_live_remote_web_fonts(id, rules);
                if !late.any_missing() {
                    late.families.clear();
                }
            }
        }
        if let Some(view) = self.views.get_mut(&id) {
            view.late_fonts = late;
        }
        relaid_out
    }

    fn declared_families(&self, id: EngineViewId, rules: Vec<FontFaceRule>) -> HashMap<String, Family> {
        let Some(view) = self.views.get(&id) else {
            return HashMap::new();
        };
        let site = self.font_site(id);
        let loader = &self.lctx.font_loader;
        let mut families: HashMap<String, Family> = HashMap::new();
        for rule in rules {
            let key = FontCacheKey::new(site.clone(), &Self::layout_font_face(&rule));
            let state = if loader.is_loaded_key(&key) || view.fonts_in_flight.contains(&key) {
                State::There
            } else if loader.is_failed(&key) || !matches!(resolve_font_source(view.url.as_ref(), &rule.src), FontSource::Remote(_)) {
                State::Failed
            } else {
                State::Missing
            };
            let family = families.entry(load_schedule::normalize_family(&rule.family)).or_default();
            family.faces.push(key.face());
            family.rules.push((rule, state));
        }
        families
    }
}
