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
use rustkit_layout::{BoxType, FontCacheKey, FontLoader, FormControlType, LayoutBox, MarkerKind, PASSWORD_MASK};

/// What the last look over a view's boxes left.
#[derive(Default)]
pub(crate) struct LateFonts {
    /// The sheets `families` was read from: those of the view's last build.
    sheets: std::rc::Weak<Vec<Stylesheet>>,
    /// Every family the document declares, by lowercase name. Empty when no face is `Missing`.
    families: HashMap<String, Family>,
    /// The styles looked up since a state last changed, by `font_family`, weight and italic.
    styles: HashMap<String, Vec<((u16, bool), Tried)>>,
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

/// How much `styles` may hold, in bytes by [`Tried::size`]. A page chooses how many styles it has,
/// how many faces each matches and how many characters it shows, so past this it starts afresh.
pub(crate) const KEPT: usize = 4 << 20;

/// The faces text of one style is drawn from, by family and index, in the order they are tried.
struct Tried {
    faces: Vec<(String, usize)>,
    /// The characters some `Missing` one of them covers, sorted and apart.
    open: Vec<(u32, u32)>,
    /// Those of them looked at: a face before a `Missing` one has them.
    settled: HashSet<char>,
}

impl Tried {
    /// About how many bytes this holds, kept under the name `list`.
    fn size(&self, list: &str) -> usize {
        let faces: usize = self.faces.iter().map(|face| std::mem::size_of_val(face) + face.0.len()).sum();
        std::mem::size_of::<Self>() + list.len() + faces + 8 * (self.open.len() + self.settled.len())
    }
}

impl LateFonts {
    /// The styles kept, their faces, and the bytes of all of it.
    #[cfg(test)]
    pub(crate) fn kept(&self) -> (usize, usize, usize) {
        let all = self.styles.iter().flat_map(|(list, of)| of.iter().map(move |(_, tried)| (list, tried)));
        all.fold((0, 0, 0), |(n, faces, bytes), (list, tried)| (n + 1, faces + tried.faces.len(), bytes + tried.size(list)))
    }

    /// Whether some face is still to be asked for.
    fn any_missing(&self) -> bool {
        self.families.values().any(|f| f.rules.iter().any(|(_, _, state)| *state == State::Missing))
    }

    /// The fetches of the faces of `keys` failed: their text goes to the next face, which a new
    /// look asks for.
    pub(crate) fn failed(&mut self, keys: &HashSet<FontCacheKey>) {
        for (_, of, state) in self.families.values_mut().flat_map(|f| &mut f.rules) {
            if *state != State::Failed && keys.contains(of) {
                *state = State::Failed;
                self.looked_at = None;
            }
        }
        self.styles.clear();
    }

    fn tried(&self, list: &str, asked: (u16, bool, f32)) -> Tried {
        let (mut faces, mut seen) = (Vec::new(), HashSet::new());
        for name in list.split(',') {
            if let Some((name, family)) = self.families.get_key_value(&load_schedule::normalize_family(name)) {
                if !seen.insert(name) {
                    continue;
                }
                faces.extend(matched_faces(&family.faces, asked).into_iter().map(|i| (name.clone(), i)));
            }
        }
        let missing = faces.iter().filter(|(name, i)| self.families[name].rules[*i].2 == State::Missing);
        let mut open: Vec<(u32, u32)> = missing
            .flat_map(|(name, i)| match self.families[name].faces[*i].unicode_range.as_slice() {
                [] => vec![(0, u32::MAX)],
                ranges => ranges.to_vec(),
            })
            .collect();
        open.sort_unstable();
        open.dedup_by(|next, kept| {
            let joins = next.0 <= kept.1.saturating_add(1);
            if joins {
                kept.1 = kept.1.max(next.1);
            }
            joins
        });
        Tried { faces, open, settled: HashSet::new() }
    }

    /// The lowest character some `Missing` face covers.
    fn lowest_missing(&self) -> u32 {
        let faces = self.families.values().flat_map(|f| f.faces.iter().zip(&f.rules));
        let missing = faces.filter(|(_, (_, _, state))| *state == State::Missing).map(|(face, _)| face);
        missing.map(|face| face.unicode_range.iter().map(|r| r.0).min().unwrap_or(0)).min().unwrap_or(u32::MAX)
    }

    /// The `Missing` faces the text under `root` would be drawn from.
    fn wanted(&mut self, root: &LayoutBox) -> Vec<(String, usize)> {
        let first_byte = utf8_lead(self.lowest_missing());
        let mut wanted = HashSet::new();
        let mut styles = std::mem::take(&mut self.styles);
        let mut held: usize = styles.iter().flat_map(|(list, of)| of.iter().map(move |(_, tried)| tried.size(list))).sum();
        each_text(root, |text, style| {
            // Most text, on a page whose unused subsets stay missing: no byte, so no character,
            // from the lowest missing one up.
            if text.bytes().max().is_none_or(|byte| byte < first_byte) {
                return;
            }
            let (weight, italic) = (style.font_weight.0, style.font_style != rustkit_css::FontStyle::Normal);
            if held > KEPT {
                styles.clear();
                held = 0;
            }
            // The options (`font-stretch`) are part of `font_family`.
            if !styles.contains_key(&style.font_family) {
                styles.insert(style.font_family.clone(), Vec::new());
            }
            let Some(of_list) = styles.get_mut(&style.font_family) else {
                return;
            };
            let at = of_list.iter().position(|(of, _)| *of == (weight, italic)).unwrap_or_else(|| {
                let tried = self.tried(style.font_families(), (weight, italic, style.font_options().stretch));
                held += tried.size(&style.font_family);
                of_list.push(((weight, italic), tried));
                of_list.len() - 1
            });
            let tried = &mut of_list[at].1;
            let Some(&(lowest, _)) = tried.open.first() else {
                return;
            };
            for ch in text.chars().filter(|ch| *ch as u32 >= lowest) {
                let at = tried.open.partition_point(|&(_, high)| high < ch as u32);
                if !tried.open.get(at).is_some_and(|&(low, _)| low <= ch as u32) || !tried.settled.insert(ch) {
                    continue;
                }
                held += 8;
                // The first face that covers the character, a failed one passed over.
                let face = tried.faces.iter().find(|(name, i)| {
                    let family = &self.families[name];
                    family.rules[*i].2 != State::Failed && family.faces[*i].covers(ch)
                });
                if let Some(face) = face.filter(|(name, i)| self.families[name].rules[*i].2 == State::Missing) {
                    wanted.insert(face.clone());
                }
            }
        });
        // What is wanted changes state, and so what is settled.
        if wanted.is_empty() && held <= KEPT {
            self.styles = styles;
        }
        wanted.into_iter().collect()
    }

    /// Mark the `wanted` faces as there, with every rule of the same file. The rules to fetch, and
    /// whether another view's fetch brought one.
    fn take(&mut self, wanted: Vec<(String, usize)>, loader: &FontLoader) -> (Vec<FontFaceRule>, bool) {
        let (mut fetch, mut loaded) = (Vec::new(), false);
        let mut files = HashSet::new();
        for (name, i) in wanted {
            let Some((rule, key, state)) = self.families.get_mut(&name).and_then(|f| f.rules.get_mut(i)) else {
                continue;
            };
            if loader.is_loaded_key(key) {
                (*state, loaded) = (State::There, true);
            } else {
                files.insert(rule.src.clone());
            }
        }
        for (rule, _, state) in self.families.values_mut().flat_map(|f| &mut f.rules) {
            if *state == State::Missing && files.contains(&rule.src) {
                *state = State::There;
                fetch.push(rule.clone());
            }
        }
        (fetch, loaded)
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

/// Each text the boxes under `root` draw, as they draw it, with its style. Text inside an inline SVG
/// has no box.
fn each_text(root: &LayoutBox, mut look: impl FnMut(&str, &ComputedStyle)) {
    let mut mask = [0; 4];
    let mask = &*PASSWORD_MASK.encode_utf8(&mut mask);
    let mut boxes = vec![root];
    while let Some(b) = boxes.pop() {
        boxes.extend(&b.children);
        match &b.box_type {
            BoxType::Text(text) => look(text, &b.style),
            BoxType::FormControl(control) => match control {
                FormControlType::TextInput { value, input_type, .. } if !value.is_empty() && input_type.eq_ignore_ascii_case("password") => {
                    look(mask, &b.style);
                }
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
            late = LateFonts { sheets: Rc::downgrade(&sheets), families, styles: HashMap::new(), looks: late.looks, looked_at: None };
            if !late.any_missing() {
                late.families.clear();
            }
        }
        let Some(view) = self.views.get(&id) else {
            return false;
        };
        let relayouts = Some(view.relayout_stats.relayouts);
        let (mut fetch, mut loaded) = (Vec::new(), false);
        if !late.families.is_empty() && late.looked_at != relayouts {
            late.looked_at = relayouts;
            late.looks += 1;
            let wanted = view.layout.as_ref().map(|root| late.wanted(root)).unwrap_or_default();
            (fetch, loaded) = late.take(wanted, &self.lctx.font_loader);
            if !late.any_missing() {
                late.families.clear();
                late.styles.clear();
            }
        }
        if !fetch.is_empty() {
            self.start_live_remote_web_fonts(id, fetch);
        }
        if loaded {
            relaid_out |= self.relayout_for(id, RelayoutCause::FontLoaded).is_ok();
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
            } else if view.fonts_failed.borrow().contains(&key) || !matches!(resolve_font_source(view.url.as_ref(), &rule.src), FontSource::Remote(_)) {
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
