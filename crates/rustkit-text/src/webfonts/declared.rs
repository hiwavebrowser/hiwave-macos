//! Which of a document's declared faces text would be drawn from, loaded or not.

use super::{covers, matched_by, Matched, WebFontFace};

impl WebFontFace {
    pub fn covers(&self, ch: char) -> bool {
        covers(&self.unicode_range, ch)
    }
}

/// Which of a family's faces, in the order declared, a character may be drawn from in the style
/// `asked` for (weight, italic, stretch in percent), in the order they are tried ([`matched_by`]).
pub fn matched_faces(faces: &[WebFontFace], asked: (u16, bool, f32)) -> Vec<usize> {
    let indexed: Vec<(usize, Matched)> = faces.iter().map(Matched::of).enumerate().collect();
    matched_by(&indexed, asked, |f| f.1).map(|f| f.0).collect()
}
