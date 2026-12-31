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
use rustkit_layout::{BoxType, FontCacheKey, FormControlType, LayoutBox, MarkerKind};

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

/// A family's faces in the order declared, with each one's rule, key and state beside it.
#[derive(Default)]
struct Family {
    faces: Vec<WebFontFace>,
    rules: Vec<(FontFaceRule, FontCacheKey, State)>,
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
        self.families.values().any(|f| f.rules.iter().any(|(_, _, state)| *state == State::Missing))
    }

    /// The fetch of the face of `key` failed: its text goes to the next face, which a new look asks for.
    pub(crate) fn failed(&mut self, key: &FontCacheKey) {
        for (_, of, state) in self.families.values_mut().flat_map(|f| &mut f.rules) {
            if of == key {
                *state = State::Failed;
                self.looked_at = None;
            }
        }
    }

    fn tried(&self, list: &str, asked: (u16, bool, f32)) -> Tried<'_> {
        let mut faces = Vec::new();
        for name in list.split(',') {
            if let Some((name, family)) = self.families.get_key_value(&load_schedule::normalize_family(name)) {
                faces.extend(matched_faces(&family.faces, asked).into_iter().map(|i| (name.as_str(), i)));
            }
        }
        let missing = faces.iter().filter(|(name, i)| self.families[*name].rules[*i].2 == State::Missing);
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

    /// The lowest character some `Missing` face covers.
    fn lowest_missing(&self) -> u32 {
        let faces = self.families.values().flat_map(|f| f.faces.iter().zip(&f.rules));
        let missing = faces.filter(|(_, (_, _, state))| *state == State::Missing).map(|(face, _)| face);
        missing.map(|face| face.unicode_range.iter().map(|r| r.0).min().unwrap_or(0)).min().unwrap_or(u32::MAX)
    }

    /// The `Missing` faces the text under `root` would be drawn from.
    fn wanted(&self, root: &LayoutBox) -> Vec<(String, usize)> {
        let first_byte = utf8_lead(self.lowest_missing());
        let mut wanted: HashSet<(&str, usize)> = HashSet::new();
        let mut styles: HashMap<(&str, u16, bool), Rc<Tried>> = HashMap::new();
        let mut last: Option<((&str, u16, bool), Rc<Tried>)> = None;
        each_text(root, |text, style| {
            // Most text, on a page whose unused subsets stay missing: no byte, so no character,
            // from the lowest missing one up.
            if text.bytes().max().is_none_or(|byte| byte < first_byte) {
                return;
            }
            let (weight, italic) = (style.font_weight.0, style.font_style != rustkit_css::FontStyle::Normal);
            // The options (`font-stretch`) are part of `font_family`.
            let key = (style.font_family.as_str(), weight, italic);
            let tried = match last.take().filter(|(of, _)| *of == key) {
                Some((_, tried)) => tried,
                None => styles.entry(key).or_insert_with(|| {
                    Rc::new(self.tried(style.font_families(), (weight, italic, style.font_options().stretch)))
                }).clone(),
            };
            last = Some((key, tried.clone()));
            let Some(&(lowest, _)) = tried.open.first() else {
                return;
            };
            for ch in text.chars().filter(|ch| *ch as u32 >= lowest) {
                let at = tried.open.partition_point(|&(_, high)| high < ch as u32);
                if !tried.open.get(at).is_some_and(|&(low, _)| low <= ch as u32) {
                    continue;
                }
                // The first face that covers the character, a failed one passed over.
                let face = tried.faces.iter().find(|(name, i)| {
                    let family = &self.families[*name];
                    family.rules[*i].2 != State::Failed && family.faces[*i].covers(ch)
                });
                if let Some(&(name, i)) = face.filter(|(name, i)| self.families[*name].rules[*i].2 == State::Missing) {
                    wanted.insert((name, i));
                }
            }
        });
        wanted.into_iter().map(|(name, i)| (name.to_string(), i)).collect()
    }
}

/// The first byte of character `c` in UTF-8; it never falls as `c` rises.
pub(crate) fn utf8_lead(c: u32) -> u8 {
    match c {
        0..=0x7F => c as u8,
        0x80..=0x7FF => 0xC0 | (c >> 6) as u8,
        0x800..=0xFFFF => 0xE0 | (c >> 12) as u8,
        0x1_0000..=0x10_FFFF => 0xF0 | (c >> 18) as u8,
        _ => u8::MAX,
    }
}

/// Each text the boxes under `root` draw, with its style. Text inside an inline SVG has no box.
fn each_text<'a>(root: &'a LayoutBox, mut look: impl FnMut(&'a str, &'a ComputedStyle)) {
    let mut boxes = vec![root];
    while let Some(b) = boxes.pop() {
        boxes.extend(&b.children);
        match &b.box_type {
            BoxType::Text(text) => look(text, &b.style),
            BoxType::FormControl(control) => match control {
                FormControlType::TextInput { value, placeholder, .. } | FormControlType::TextArea { value, placeholder, .. } => {
                    look(if value.is_empty() { placeholder } else { value }, &b.style);
                }
                FormControlType::Button { label, .. } => look(label, &b.style),
                FormControlType::Select { options, .. } => options.iter().for_each(|option| look(option, &b.style)),
                FormControlType::Checkbox { .. } | FormControlType::Radio { .. } => {}
            },
            _ => {}
        }
        if let Some(marker) = &b.list_marker {
            if let MarkerKind::Text(text) = &marker.kind {
                look(text, marker.style.as_deref().unwrap_or(&b.style));
            }
        }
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
                if let Some((rule, _, state)) = late.families.get_mut(&name).and_then(|f| f.rules.get_mut(i)) {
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
            family.rules.push((rule, key, state));
        }
        families
    }
}
