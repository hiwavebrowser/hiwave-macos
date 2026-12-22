//! The faces of a `font-family` list beside a run's own (CSS Fonts 4 §5.3): each character is drawn
//! from the first face in the list that covers it, and only a character no listed face has goes to
//! the system's fallback.
//!
//! A run's own (primary) face is the first available font: the first family that resolves and, for
//! a web font, covers U+0020. Most runs are drawn from it whole; [`ListFaces::new`] costs them a
//! look at the registry, and [`ListFaces::watches`] says when the characters need a look at all.

use crate::text::{FontFamilyChain, TextShaper};
use core_text::font::CTFont;
use rustkit_text::webfonts::{self, Matched};
use rustkit_text::GlyphFace;
use std::sync::Arc;

/// One face beside the primary that this run has asked for.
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
}

/// A character's face and its glyph there.
#[derive(Clone, Copy)]
pub(crate) struct ListedGlyph {
    pub(crate) face: GlyphFace,
    pub(crate) glyph: u16,
    index: usize,
}

pub(crate) struct ListFaces<'a> {
    chain: &'a FontFamilyChain,
    size: f32,
    weight: u16,
    italic: bool,
    /// The primary's place in the chain, None when no family of it resolved.
    primary: Option<usize>,
    primary_ranges: Option<Arc<[(u32, u32)]>>,
    /// Web faces that go before the primary: the faces of earlier families, and later-declared
    /// faces of its own.
    before: Vec<Matched>,
    /// Earlier-declared faces of the primary's own family.
    beside: Vec<Matched>,
    faces: Vec<Face>,
}

impl<'a> ListFaces<'a> {
    pub(crate) fn new(
        chain: &'a FontFamilyChain,
        primary: Option<usize>,
        size: f32,
        weight: u16,
        italic: bool,
    ) -> Self {
        let mut lists = Self {
            chain,
            size,
            weight,
            italic,
            primary,
            primary_ranges: None,
            before: Vec::new(),
            beside: Vec::new(),
            faces: Vec::new(),
        };
        if !webfonts::any_installed() {
            return lists;
        }
        for (i, family) in chain.all_families().enumerate() {
            if primary.is_some_and(|p| i > p) {
                break;
            }
            let Some(matched) = webfonts::matched(family, weight, italic) else { continue };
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
        lists
    }

    /// Whether a character the primary has a glyph for may still belong to another face.
    pub(crate) fn watches(&self) -> bool {
        !self.before.is_empty() || self.primary_ranges.as_ref().is_some_and(|r| !r.is_empty())
    }

    /// Whether the primary's `unicode-range` lets it draw `ch`.
    pub(crate) fn primary_covers(&self, ch: char) -> bool {
        self.primary_ranges.as_ref().map_or(true, |r| webfonts::covers(r, ch))
    }

    /// `ch` in a face that goes before the primary.
    pub(crate) fn before(&mut self, ch: char) -> Option<ListedGlyph> {
        for i in 0..self.before.len() {
            if webfonts::covers(&self.before[i].ranges, ch) {
                let face = self.before[i].clone();
                if let Some(found) = self.web_glyph(&face, ch) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// `ch`, which the primary does not draw, in a later face of the list; the standard font is the
    /// last of them.
    pub(crate) fn after(&mut self, ch: char) -> Option<ListedGlyph> {
        for i in 0..self.beside.len() {
            if webfonts::covers(&self.beside[i].ranges, ch) {
                let face = self.beside[i].clone();
                if let Some(found) = self.web_glyph(&face, ch) {
                    return Some(found);
                }
            }
        }
        let chain = self.chain;
        for (i, family) in chain.listed_families() {
            if self.primary.map_or(false, |p| i <= p) {
                continue;
            }
            let web = webfonts::matched(family, self.weight, self.italic);
            for face in web.iter().flatten().filter(|f| webfonts::covers(&f.ranges, ch)) {
                if let Some(found) = self.web_glyph(face, ch) {
                    return Some(found);
                }
            }
            if web.is_none() {
                let index = self.index_of(Source::Installed(i), |lists| {
                    TextShaper::create_ct_font_with_traits(family, lists.size, lists.weight, lists.italic).ok()
                });
                if let Some(found) = self.glyph_in(index, ch) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// The font a glyph's face is.
    pub(crate) fn font(&self, glyph: &ListedGlyph) -> Option<&CTFont> {
        self.faces[glyph.index].font.as_ref()
    }

    fn web_glyph(&mut self, face: &Matched, ch: char) -> Option<ListedGlyph> {
        let index = self.index_of(Source::Web(face.id), |lists| {
            Some(core_text::font::new_from_CGFont(&face.cgfont, lists.size as f64))
        });
        self.glyph_in(index, ch)
    }

    fn index_of(&mut self, source: Source, make: impl FnOnce(&Self) -> Option<CTFont>) -> usize {
        if let Some(i) = self.faces.iter().position(|f| f.source == source) {
            return i;
        }
        let font = make(self);
        self.faces.push(Face { source, font, named: None });
        self.faces.len() - 1
    }

    fn glyph_in(&mut self, index: usize, ch: char) -> Option<ListedGlyph> {
        let (size, weight, italic) = (self.size, self.weight, self.italic);
        let face = &mut self.faces[index];
        let font = face.font.as_ref()?;
        let glyph = rustkit_text::macos::glyph_for(font, ch)?;
        let web = match face.source {
            Source::Web(id) => id,
            Source::Installed(_) => 0,
        };
        let named = *face
            .named
            .get_or_insert_with(|| rustkit_text::macos::intern_listed_face(font, size, web, weight, italic));
        Some(ListedGlyph { face: named, glyph, index })
    }
}
