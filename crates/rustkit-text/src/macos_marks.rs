//! Combining marks, asked of ICU.

/// Whether `ch` is a combining mark (Unicode general category M): it belongs to the letter before it.
/// Selectors and joiners are not counted ([`crate::is_default_ignorable`]).
pub fn is_combining_mark(ch: char) -> bool {
    // Mn, Me and Mc in ICU's `UCharCategory`.
    ch >= '\u{300}' && (6..=8).contains(&category(ch)) && !crate::is_default_ignorable(ch)
}

/// Whether `ch` is a mark that takes no width of its own (Mn).
pub fn is_nonspacing_mark(ch: char) -> bool {
    ch >= '\u{300}' && category(ch) == 6
}

fn category(ch: char) -> i8 {
    #[link(name = "icucore")]
    extern "C" {
        fn u_charType(c: i32) -> i8;
    }
    // SAFETY: a pure lookup on a code point; ICU accepts any i32.
    unsafe { u_charType(ch as i32) }
}

/// The letter `letter` and `mark` compose to (NFC): `e` and U+0301 are `é`.
pub fn compose(letter: char, mark: char) -> Option<char> {
    use std::ffi::c_void;
    #[link(name = "icucore")]
    extern "C" {
        fn unorm2_getNFCInstance(error: *mut i32) -> *const c_void;
        fn unorm2_composePair(norm: *const c_void, a: i32, b: i32) -> i32;
    }
    let mut error = 0;
    // SAFETY: the instance is ICU's own, never freed; `error` outlives the call. A negative result
    // is no composition.
    let composed = unsafe {
        let nfc = unorm2_getNFCInstance(&mut error);
        if error > 0 || nfc.is_null() {
            return None;
        }
        unorm2_composePair(nfc, letter as i32, mark as i32)
    };
    u32::try_from(composed).ok().and_then(char::from_u32)
}
