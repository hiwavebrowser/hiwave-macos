//! Which web fonts text has asked for.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::webfonts::{covers, current, matched_by, Matched, WebFontFace};

/// Set once text asks for a face whose file is not here. Shared with the engine, which then
/// fetches the file.
#[derive(Debug, Clone, Default)]
pub struct Wanted(Arc<AtomicBool>);

thread_local! {
    static MUTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Wanted {
    pub(crate) fn set(&self) {
        if !MUTED.with(std::cell::Cell::get) {
            self.0.store(true, Ordering::Release);
        }
    }

    /// Script asks for the file.
    pub fn ask(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    /// What `f` looks up wants no face: it shapes text no page has.
    pub fn muted<R>(f: impl FnOnce() -> R) -> R {
        struct Before(bool);
        impl Drop for Before {
            fn drop(&mut self) {
                MUTED.with(|m| m.set(self.0));
            }
        }
        let _before = Before(MUTED.with(|m| m.replace(true)));
        f()
    }
}

/// Whether this thread's document declares a face whose file is not here.
pub fn awaits_any() -> bool {
    current().faces().iter().any(|face| face.wanted.is_some())
}

/// Ask for the file of `family`'s face for U+0020 at this style (weight, italic, stretch in
/// percent), if it is not here. False when the document declares no such face.
pub fn ask_first_available(family: &str, style: (u16, bool, f32)) -> bool {
    let set = current();
    let family = family.trim();
    let faces: Vec<&WebFontFace> = set.faces().iter().filter(|f| f.family.trim().eq_ignore_ascii_case(family)).collect();
    let found = matched_by(&faces, style, |f| Matched::of(f)).find(|f| covers(&f.unicode_range, ' '));
    if let Some(wanted) = found.and_then(|f| f.wanted.as_ref()) {
        wanted.set();
    }
    found.is_some()
}

/// The places in `faces` of those of `family` that `text` would be drawn from at this style, their
/// files here or not.
pub fn faces_for(faces: &[WebFontFace], family: &str, style: (u16, bool, f32), text: &str) -> Vec<usize> {
    let family = family.trim();
    let named: Vec<usize> =
        (0..faces.len()).filter(|&at| faces[at].family.trim().eq_ignore_ascii_case(family)).collect();
    let mut left: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    for &at in matched_by(&named, style, |&at| Matched::of(&faces[at])) {
        let before = left.len();
        left.retain(|&c| !covers(&faces[at].unicode_range, c));
        if left.len() < before {
            found.push(at);
        }
    }
    found.sort_unstable();
    found
}
