//! The faces of a `font-family` list beside a run's own (CSS Fonts 4 §5.3): each character is drawn
//! from the first face in the list that covers it, and only a character no listed face has goes to
//! the system's fallback. A letter and its combining marks are one character here: they come from
//! one face.
//!
//! A run's own (primary) face is the first available font: the first family that resolves and, for
//! a web font, covers U+0020. Most runs are drawn from it whole: a printable ASCII character that is
//! the primary's costs one bit test ([`ListFaces::is_plain`]). The faces of a list are looked up
//! once per list, style, size and web-font set, not once per run ([`ListFaces::of`]).

use crate::text::{FaceIdentity, FontFamilyChain, ShapedRun, TextShaper};
use core_graphics::geometry::CGSize;
use core_text::font::CTFont;
use rustkit_css::{FontStretch, FontStyle, FontWeight};
use rustkit_text::macos::{apple_emoji_advance, blink_ascent, glyph_advance, is_color_face};
use rustkit_text::macos_listed::{glyph_for, intern_listed_face, listed_font};
use rustkit_text::macos_marks::{compose, is_combining_mark, is_nonspacing_mark};
use rustkit_text::webfonts::{self, ListedFace};
use rustkit_text::{FaceRequest, GlyphFace, Variation};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// One face beside the primary that this list has been asked for.
struct Face {
    source: Source,
    /// None: the family is not installed.
    font: Option<CTFont>,
    /// Its name on the display list, once a character is drawn from it.
    named: Option<GlyphFace>,
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    /// A web face, by file.
    Web(u64),
    /// An installed family, by its place in the chain.
    Installed(usize),
    /// A face the system gave for a character no listed face has, by its display-list name.
    System(GlyphFace),
}

/// A character's face and its glyph there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ListedGlyph {
    /// None: the run's own face (with a glyph that is not the character's own).
    pub(crate) face: Option<GlyphFace>,
    pub(crate) glyph: u16,
    /// A mark whose letter's glyph has it composed: no advance, nothing drawn.
    pub(crate) folded: bool,
    index: usize,
}

struct Key {
    chain: FontFamilyChain,
    size: u32,
    weight: u16,
    italic: bool,
}

impl Key {
    fn is(&self, chain: &FontFamilyChain, size: u32, weight: u16, italic: bool) -> bool {
        self.size == size
            && self.weight == weight
            && self.italic == italic
            && self.chain.primary == chain.primary
            && self.chain.fallbacks == chain.fallbacks
            && self.chain.stand_ins == chain.stand_ins
    }

    fn request(&self) -> FaceRequest {
        self.chain.request(self.weight, self.italic)
    }
}

pub(crate) struct ListFaces {
    key: Key,
    /// The primary's place in the chain, None when no family of it resolved.
    primary: Option<usize>,
    primary_ranges: Option<Arc<[(u32, u32)]>>,
    /// Web faces that go before the primary: the faces of earlier families, and later-declared
    /// faces of its own.
    before: Vec<ListedFace>,
    /// Earlier-declared faces of the primary's own family.
    beside: Vec<ListedFace>,
    /// Bit c: ASCII character c is the primary's if it has the glyph.
    plain: u128,
    faces: RefCell<Vec<Face>>,
    /// The families after the primary, with the web faces of those the document declares.
    later: OnceCell<Vec<(usize, Option<Vec<ListedFace>>)>>,
    /// What [`Self::find`] answered for a single character: a family can be a hundred subsets.
    known: RefCell<HashMap<char, Option<ListedGlyph>>>,
}

/// Characters a list remembers before it starts over.
const KNOWN: usize = 8192;

/// Lists kept per thread. A page uses a few dozen (family list, style, size) combinations.
const KEPT: usize = 64;

thread_local! {
    /// The web-font generation the lists were made at, the lists, and where the next one goes.
    static LISTS: RefCell<(u64, Vec<Rc<ListFaces>>, usize)> = const { RefCell::new((0, Vec::new(), 0)) };
}

#[cfg(test)]
thread_local! {
    /// Test-only: characters of the clusters looked up and units cleared of kerning, on this thread.
    static WALKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn count_walked(n: usize) {
    WALKED.with(|w| w.set(w.get() + n));
}

/// Test-only: how far [`count_walked`] got on this thread.
#[cfg(test)]
pub(crate) fn walked() -> usize {
    WALKED.with(|w| w.get())
}

impl ListFaces {
    /// The faces of `chain` at this style and size, whose own face is at `primary` in it.
    pub(crate) fn of(chain: &FontFamilyChain, primary: Option<usize>, size: f32, weight: u16, italic: bool) -> Rc<Self> {
        let generation = webfonts::generation();
        let bits = size.to_bits();
        LISTS.with(|lists| {
            let (at, kept, next) = &mut *lists.borrow_mut();
            if *at != generation {
                (*at, *next) = (generation, 0);
                kept.clear();
            }
            if let Some(found) = kept.iter().find(|l| l.key.is(chain, bits, weight, italic)) {
                return found.clone();
            }
            let key = Key { chain: chain.clone(), size: bits, weight, italic };
            let made = Rc::new(Self::new(key, primary));
            if kept.len() < KEPT {
                kept.push(made.clone());
            } else {
                kept[*next] = made.clone();
                *next = (*next + 1) % KEPT;
            }
            made
        })
    }

    fn new(key: Key, primary: Option<usize>) -> Self {
        let mut lists = Self {
            key,
            primary,
            primary_ranges: None,
            before: Vec::new(),
            beside: Vec::new(),
            plain: !0,
            faces: RefCell::new(Vec::new()),
            later: OnceCell::new(),
            known: RefCell::new(HashMap::new()),
        };
        if !webfonts::any_installed() {
            return lists;
        }
        let request = lists.key.request();
        for (i, family) in lists.key.chain.all_families().enumerate() {
            if primary.is_some_and(|p| i > p) {
                break;
            }
            let Some(matched) = webfonts::matched(family, &request, f32::from_bits(lists.key.size)) else { continue };
            for face in matched {
                if primary != Some(i) {
                    lists.before.push(face);
                } else if lists.primary_ranges.is_some() {
                    lists.beside.push(face);
                } else if webfonts::covers(&face.ranges, ' ') {
                    lists.primary_ranges = Some(face.ranges);
                } else {
                    lists.before.push(face);
                }
            }
        }
        for c in (0u8..128).map(char::from) {
            if !lists.primary_covers(c) || lists.before.iter().any(|f| webfonts::covers(&f.ranges, c)) {
                lists.plain &= !(1 << c as u32);
            }
        }
        lists
    }

    /// Whether `ch` is the primary's without a further look, if it has the glyph.
    pub(crate) fn is_plain(&self, ch: char) -> bool {
        (ch as u32) < 128 && self.plain >> ch as u32 & 1 == 1
    }

    /// Whether a character the primary has a glyph for may still belong to another face.
    pub(crate) fn watches(&self) -> bool {
        !self.before.is_empty() || self.primary_ranges.as_ref().is_some_and(|r| !r.is_empty())
    }

    /// Whether the primary's `unicode-range` lets it draw `ch`.
    pub(crate) fn primary_covers(&self, ch: char) -> bool {
        self.primary_ranges.as_ref().map_or(true, |r| webfonts::covers(r, ch))
    }

    /// The faces of `cluster` (a character, or a letter and its marks), one entry a character, from
    /// the first face in the list that has all of it: as it stands, or composed into one letter.
    /// None: no listed face does, or it is one character and the primary's.
    pub(crate) fn find(&self, cluster: &[char], primary: &CTFont) -> Option<Vec<ListedGlyph>> {
        let &[ch] = cluster else { return self.search(cluster, primary) };
        if let Some(known) = self.known.borrow().get(&ch) {
            return known.map(|glyph| vec![glyph]);
        }
        let found = self.search(cluster, primary);
        let mut known = self.known.borrow_mut();
        if known.len() >= KNOWN {
            known.clear();
        }
        known.insert(ch, found.as_ref().map(|glyphs| glyphs[0]));
        found
    }

    fn later(&self) -> &[(usize, Option<Vec<ListedFace>>)] {
        self.later.get_or_init(|| {
            let request = self.key.request();
            self.key
                .chain
                .listed_families()
                .filter(|(i, _)| self.primary.map_or(true, |p| *i > p))
                .map(|(i, family)| (i, webfonts::matched(family, &request, f32::from_bits(self.key.size))))
                .collect()
        })
    }

    fn search(&self, cluster: &[char], primary: &CTFont) -> Option<Vec<ListedGlyph>> {
        let of_web = |face: &ListedFace| {
            // The range first: it turns most faces away before they need a font.
            if !webfonts::covers(&face.ranges, cluster[0]) {
                return None;
            }
            self.glyphs(self.web(face), cluster, |c| webfonts::covers(&face.ranges, c))
        };
        if let Some(found) = self.before.iter().find_map(of_web) {
            return Some(found);
        }
        if let Some(glyphs) = glyphs_in(primary, cluster, |c| self.primary_covers(c)) {
            return (cluster.len() > 1).then(|| {
                glyphs.into_iter().map(|(glyph, folded)| ListedGlyph { face: None, glyph, folded, index: 0 }).collect()
            });
        }
        if let Some(found) = self.beside.iter().find_map(of_web) {
            return Some(found);
        }
        for (i, web) in self.later() {
            match web {
                Some(web) => {
                    if let Some(found) = web.iter().find_map(of_web) {
                        return Some(found);
                    }
                }
                None => {
                    let index = self.index_of(Source::Installed(*i), || {
                        let size = f32::from_bits(self.key.size);
                        let family = self.key.chain.all_families().nth(*i)?;
                        TextShaper::create_ct_font_with_traits(family, size, &self.key.request()).ok()
                    });
                    if let Some(found) = self.glyphs(index, cluster, |_| true) {
                        return Some(found);
                    }
                }
            }
        }
        // Marks no listed face has together with their letter: the system's face for the letter, if
        // it has all of it, else the run's own face, a missing glyph's box and all. A missing
        // non-spacing mark takes no width, but in the Indic scripts it does (Chrome 148).
        if cluster.len() == 1 || rustkit_text::macos::has_emoji_presentation(cluster[0]) {
            return None;
        }
        let own = |&c: &char| {
            let glyph = glyph_for(primary, c).filter(|_| self.primary_covers(c)).unwrap_or(0);
            let folded = glyph == 0 && cluster[0] < '\u{900}' && is_nonspacing_mark(c);
            ListedGlyph { face: None, glyph, folded, index: 0 }
        };
        self.system(cluster, primary).or_else(|| Some(cluster.iter().map(own).collect()))
    }

    fn system(&self, cluster: &[char], primary: &CTFont) -> Option<Vec<ListedGlyph>> {
        // The system answers with the font itself for a letter it has.
        if glyph_for(primary, cluster[0]).is_some() {
            return None;
        }
        let (font, _) = rustkit_text::macos::fallback_face_for(primary, cluster[0])?;
        glyphs_in(&font, cluster, |_| true)?;
        let size = f32::from_bits(self.key.size);
        let named = intern_listed_face(&font, size, self.key.request().face_key(0), self.key.weight, self.key.italic);
        let index = self.index_of(Source::System(named), || Some(font));
        self.glyphs(index, cluster, |_| true)
    }

    /// Where the family list draws `cluster` (a character, or a letter and its marks) from, unless
    /// the run's own face draws it as it stands.
    fn look_up(&self, primary: &CTFont, cluster: &[char], next: Option<char>, has_glyph: bool) -> Option<Vec<ListedGlyph>> {
        #[cfg(test)]
        count_walked(cluster.len());
        let c = cluster[0];
        // Spaces are the run's own face's whatever its range says (Chrome 148 keeps a NBSP outside
        // it there), as long as it has the glyph.
        if c.is_control() || (c.is_whitespace() && has_glyph) || rustkit_text::is_default_ignorable(c) {
            return None;
        }
        // U+FE0F asks for the emoji face, before any listed family that has the character.
        if Variation::after(next) == Variation::Emoji
            && rustkit_text::macos::has_emoji_property(c)
        {
            return None;
        }
        self.find(cluster, primary)
    }

    /// The font a glyph's face is; None for the run's own.
    pub(crate) fn font(&self, glyph: &ListedGlyph) -> Option<CTFont> {
        glyph.face?;
        self.faces.borrow()[glyph.index].font.clone()
    }

    fn web(&self, face: &ListedFace) -> usize {
        self.index_of(Source::Web(face.id), || {
            Some(face.font(f32::from_bits(self.key.size)))
        })
    }

    fn index_of(&self, source: Source, make: impl FnOnce() -> Option<CTFont>) -> usize {
        if let Some(i) = self.faces.borrow().iter().position(|f| f.source == source) {
            return i;
        }
        let font = make();
        let mut faces = self.faces.borrow_mut();
        faces.push(Face { source, font, named: None });
        faces.len() - 1
    }

    fn glyphs(&self, index: usize, cluster: &[char], covers: impl Fn(char) -> bool) -> Option<Vec<ListedGlyph>> {
        let mut faces = self.faces.borrow_mut();
        let face = &mut faces[index];
        let font = face.font.as_ref()?;
        let glyphs = glyphs_in(font, cluster, covers)?;
        let web = match face.source {
            Source::Web(id) => id,
            Source::Installed(_) | Source::System(_) => self.key.request().face_key(0),
        };
        let (size, weight, italic) = (f32::from_bits(self.key.size), self.key.weight, self.key.italic);
        let named = Some(*face.named.get_or_insert_with(|| intern_listed_face(font, size, web, weight, italic)));
        Some(glyphs.into_iter().map(|(glyph, folded)| ListedGlyph { face: named, glyph, folded, index }).collect())
    }
}

/// The characters of one run that another face of its family list draws.
pub(crate) struct PlacedChars {
    lists: Rc<ListFaces>,
    /// By character index; empty when the run's own face draws all of them.
    glyphs: Vec<Option<ListedGlyph>>,
}

impl PlacedChars {
    /// `chars` are the run's, `ids` the glyphs its own face `font` has for them, by UTF-16 unit.
    pub(crate) fn of(
        chain: &FontFamilyChain,
        primary: Option<usize>,
        size: f32,
        request: &FaceRequest,
        font: &CTFont,
        chars: &[char],
        ids: &[u16],
    ) -> Self {
        let lists = ListFaces::of(chain, primary, size, request.weight, request.italic);
        let mut glyphs: Vec<Option<ListedGlyph>> = Vec::new();
        let is_mark = |i: usize| chars.get(i).is_some_and(|&c| is_combining_mark(c));
        if !(lists.watches() || ids.contains(&0) || (1..chars.len()).any(is_mark)) {
            return Self { lists, glyphs };
        }
        let mut unit = 0;
        for (i, &c) in chars.iter().enumerate() {
            let has_glyph = ids[unit] != 0;
            unit += c.len_utf16();
            if has_glyph && lists.is_plain(c) && !is_mark(i + 1) {
                continue;
            }
            // A letter's marks were placed with it.
            if glyphs.get(i).copied().flatten().is_some() {
                continue;
            }
            let mut end = i + 1;
            while !c.is_whitespace() && is_mark(end) {
                end += 1;
            }
            let Some(found) = lists.look_up(font, &chars[i..end], chars.get(i + 1).copied(), has_glyph) else {
                continue;
            };
            glyphs.resize(chars.len(), None);
            for (slot, glyph) in glyphs[i..].iter_mut().zip(found) {
                *slot = Some(glyph);
            }
        }
        Self { lists, glyphs }
    }

    fn get(&self, i: usize) -> Option<ListedGlyph> {
        self.glyphs.get(i).copied().flatten()
    }

    /// What character `i` is drawn from; None if the list has no say in it.
    pub(crate) fn face(&self, i: usize) -> Option<GlyphFace> {
        let glyph = self.get(i)?;
        Some(if glyph.folded { GlyphFace::Ignorable } else { glyph.face.unwrap_or(GlyphFace::Primary) })
    }

    /// Whether the glyph id character `i` (`c`) has may be drawn.
    pub(crate) fn primary_may_draw(&self, i: usize, c: char) -> bool {
        self.get(i).is_some() || self.lists.primary_covers(c)
    }

    /// The font of character `i`, if it is not the run's own.
    pub(crate) fn font(&self, i: usize) -> Option<CTFont> {
        self.lists.font(&self.get(i)?)
    }

    /// Ascent, descent and leading of that font.
    pub(crate) fn extents(&self, i: usize) -> Option<(f32, f32, f32)> {
        let font = self.font(i)?;
        Some((blink_ascent(&font), font.descent() as f32, font.leading() as f32))
    }

    /// The run's pair kerning by UTF-16 unit. Each stretch in one face is kerned in it, and nothing
    /// is kerned across two. The placed characters' glyph ids and nominal advances in `glyph_ids`
    /// and `advances` become those of their own faces.
    pub(crate) fn kern(
        &self,
        primary: &CTFont,
        text: &str,
        chars: &[char],
        glyph_ids: &mut [u16],
        advances: &mut [CGSize],
        size: f32,
    ) -> Vec<f32> {
        if self.glyphs.is_empty() {
            return TextShaper::kerning_deltas(primary, text, advances, size);
        }
        let mut kern = Vec::with_capacity(glyph_ids.len());
        let mut start = 0;
        while start < chars.len() {
            let face_at = |i: usize| self.glyphs[i].and_then(|g: ListedGlyph| g.face);
            let end = (start..chars.len()).find(|&i| face_at(i) != face_at(start)).unwrap_or(chars.len());
            let own = self.font(start);
            let font = own.as_ref().unwrap_or(primary);
            let stretch: String = chars[start..end].iter().collect();
            let from = kern.len();
            let (mut unit, mut letter) = (from, from);
            let mut missing: Vec<std::ops::Range<usize>> = Vec::new();
            for (c, glyph) in chars[start..end].iter().zip(&self.glyphs[start..end]) {
                if !is_combining_mark(*c) {
                    letter = unit;
                }
                if let Some(glyph) = glyph {
                    if glyph.glyph == 0 {
                        let to = unit + c.len_utf16();
                        match missing.last_mut() {
                            Some(units) if units.start == letter => units.end = to,
                            _ => missing.push(letter..to),
                        }
                    }
                    glyph_ids[unit] = glyph.glyph;
                    advances[unit].width =
                        if glyph.folded { 0.0 } else { glyph_advance(font, glyph.glyph) as f64 };
                }
                unit += c.len_utf16();
            }
            if apple_emoji_advance(font).is_some() {
                // Its advance is Chrome's, not Core Text's: the difference is not kerning.
                kern.resize(unit, 0.0);
            } else {
                kern.extend(TextShaper::kerning_deltas(font, &stretch, &advances[from..unit], size));
                // Core Text sets a letter whose mark the font lacks in another font, so its pen
                // move is no kerning.
                for units in missing {
                    #[cfg(test)]
                    count_walked(units.len());
                    kern[units].fill(0.0);
                }
            }
            start = end;
        }
        kern
    }
}

/// The larger of two faces' ascent, descent and leading, each by itself.
pub(crate) fn largest_extents(a: Option<(f32, f32, f32)>, b: Option<(f32, f32, f32)>) -> Option<(f32, f32, f32)> {
    match (a, b) {
        (Some(a), Some(b)) => Some((a.0.max(b.0), a.1.max(b.1), a.2.max(b.2))),
        _ => a.or(b),
    }
}

/// The face of a run drawn whole from one other face of its list (CJK text in a CJK subset): it is
/// that face's run. None for a colour face.
pub(crate) fn whole_run_face(run: &ShapedRun) -> Option<FaceIdentity> {
    let own = run.glyphs.first()?.face;
    let GlyphFace::Listed(number) = own else { return None };
    let whole = run.glyphs.iter().all(|g| {
        // A mark composed into its letter is that face's blank.
        let folded = g.face == GlyphFace::Ignorable && !rustkit_text::is_default_ignorable(g.character);
        g.face == own || folded
    });
    let (id, font) = listed_font(number).filter(|(_, font)| whole && !is_color_face(font))?;
    Some(FaceIdentity { id, postscript_name: font.postscript_name(), face_index: 0 })
}

impl TextShaper {
    /// The face `c` (with the selector `variation` after it) is drawn from in page text of this
    /// family list and style, for text painted without a record from layout (text controls).
    pub fn char_face(
        &self,
        c: char,
        variation: Variation,
        font_chain: &FontFamilyChain,
        weight: FontWeight,
        style: FontStyle,
        size: f32,
    ) -> Option<GlyphFace> {
        let mut text = String::from(c);
        match variation {
            Variation::None => {}
            Variation::Text => text.push('\u{FE0E}'),
            Variation::Emoji => text.push('\u{FE0F}'),
        }
        let run = self.shape_shared(&text, font_chain, weight, style, FontStretch::Normal, size).ok()?;
        run.glyphs.first().map(|g| g.face)
    }
}

/// `cluster`'s glyphs in `font`, and which of them are folded into the letter before: composed into
/// one letter if the font has it, as HarfBuzz prefers, else character by character. None unless the
/// font has all of it.
fn glyphs_in(font: &CTFont, cluster: &[char], covers: impl Fn(char) -> bool) -> Option<Vec<(u16, bool)>> {
    let has = |c: char| if covers(c) { glyph_for(font, c) } else { None };
    if cluster.len() > 1 {
        let whole = cluster[1..].iter().try_fold(cluster[0], |letter, &mark| compose(letter, mark));
        if let (Some(glyph), Some(blank)) = (whole.and_then(has), glyph_for(font, ' ')) {
            let marks = std::iter::repeat((blank, true)).take(cluster.len() - 1);
            return Some(std::iter::once((glyph, false)).chain(marks).collect());
        }
    }
    cluster.iter().map(|&c| has(c).map(|glyph| (glyph, false))).collect()
}
