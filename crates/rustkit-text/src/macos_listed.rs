//! The faces characters of a run are drawn from beside its own, by the number that names them on the
//! display list (`GlyphFace::Listed`).

use crate::macos::intern_face;
use crate::GlyphFace;
use core_text::font::CTFont;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

/// Faces held. Past it the table starts over, and a new generation makes layout shape again.
const MAX_FACES: usize = 1024;

#[derive(Default)]
struct Faces {
    /// Number to the face's id and its font (at the size it was first shaped at), and back.
    fonts: HashMap<u16, (u64, CTFont)>,
    numbers: HashMap<u64, u16>,
    next: u16,
}

fn faces() -> MutexGuard<'static, Faces> {
    static FACES: OnceLock<Mutex<Faces>> = OnceLock::new();
    FACES.get_or_init(Default::default).lock().unwrap_or_else(PoisonError::into_inner)
}

impl Faces {
    /// Numbers wrap at 65536 but at most `MAX_FACES` are held, so a number is reused only long
    /// after the runs that named it are gone.
    fn number(&mut self, id: u64, font: &CTFont) -> u16 {
        if let Some(&n) = self.numbers.get(&id) {
            return n;
        }
        if self.fonts.len() >= MAX_FACES {
            self.fonts.clear();
            self.numbers.clear();
            crate::webfonts::bump_generation();
        }
        let n = self.next;
        self.next = n.wrapping_add(1);
        self.numbers.insert(id, n);
        self.fonts.insert(n, (id, font.clone()));
        n
    }
}

/// Record `font` as such a face ([`intern_face`]'s arguments) and return its name.
pub fn intern_listed_face(font: &CTFont, size: f32, web_face: u64, weight: u16, italic: bool) -> GlyphFace {
    let (id, _) = intern_face(font, size, web_face, weight, italic);
    GlyphFace::Listed(faces().number(id, font))
}

/// The face id (as [`intern_face`]) and font of `GlyphFace::Listed(number)`, if still held. The font
/// is at whatever size it was first shaped at.
pub fn listed_font(number: u16) -> Option<(u64, CTFont)> {
    faces().fonts.get(&number).cloned()
}

/// The glyph `font` has for `ch`.
pub fn glyph_for(font: &CTFont, ch: char) -> Option<u16> {
    crate::macos::color_glyph_id(font, ch)
}
