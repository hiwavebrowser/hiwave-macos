//! A dead key with no text field to compose in (Option+e on a US layout): the page hears a key named "Dead", as in
//! Chrome. AppKit gives such a key no text; so it does keys that are not dead (keypad Enter's neighbours, volume keys
//! sent as keys, a combination the layout leaves empty), and those stay out of the page.
//!
//! objc 0.2's `msg_send!` tests `feature = "cargo-clippy"`, which this toolchain does not declare.
#![allow(unexpected_cfgs)]

/// The `KeyboardEvent.code` of the keys that write, by macOS keyCode (`kVK_ANSI_*`, `kVK_ISO_Section`).
const WRITING_KEYS: [(u16, &str); 48] = [
    (0, "KeyA"), (1, "KeyS"), (2, "KeyD"), (3, "KeyF"), (4, "KeyH"), (5, "KeyG"), (6, "KeyZ"), (7, "KeyX"),
    (8, "KeyC"), (9, "KeyV"), (10, "IntlBackslash"), (11, "KeyB"), (12, "KeyQ"), (13, "KeyW"), (14, "KeyE"),
    (15, "KeyR"), (16, "KeyY"), (17, "KeyT"), (18, "Digit1"), (19, "Digit2"), (20, "Digit3"), (21, "Digit4"),
    (22, "Digit6"), (23, "Digit5"), (24, "Equal"), (25, "Digit9"), (26, "Digit7"), (27, "Minus"), (28, "Digit8"),
    (29, "Digit0"), (30, "BracketRight"), (31, "KeyO"), (32, "KeyU"), (33, "BracketLeft"), (34, "KeyI"),
    (35, "KeyP"), (37, "KeyL"), (38, "KeyJ"), (39, "Quote"), (40, "KeyK"), (41, "Semicolon"), (42, "Backslash"),
    (43, "Comma"), (44, "Slash"), (45, "KeyN"), (46, "KeyM"), (47, "Period"), (50, "Backquote"),
];

/// The dead keys held down whose press a page heard.
#[derive(Default)]
pub(crate) struct DeadKeys {
    down: Vec<u16>,
}

impl DeadKeys {
    /// The `code` of a key the page hears as "Dead", or `None`. `text` is what the key types, `dead_on_layout` whether
    /// the layout calls it dead with the modifiers held (asked only of a writing key with no text). A release is one
    /// only after its press was: a dead key that composed in a field keeps its release to itself.
    pub(crate) fn code(&mut self, keycode: u16, up: bool, text: &str, dead_on_layout: impl FnOnce() -> bool) -> Option<&'static str> {
        let held = self.down.iter().position(|k| *k == keycode).map(|at| self.down.swap_remove(at)).is_some();
        let code = WRITING_KEYS.iter().find(|(k, _)| *k == keycode).map(|(_, code)| *code)?;
        if !text.is_empty() || (up && !held) || !dead_on_layout() {
            return None;
        }
        if !up {
            self.down.push(keycode);
        }
        Some(code)
    }
}

#[cfg(target_os = "macos")]
mod layout {
    use std::ffi::c_void;

    #[link(name = "Carbon", kind = "framework")]
    extern "C" {
        static kTISPropertyUnicodeKeyLayoutData: *const c_void;
        fn TISCopyCurrentKeyboardLayoutInputSource() -> *const c_void;
        fn TISGetInputSourceProperty(source: *const c_void, key: *const c_void) -> *const c_void;
        fn LMGetKbdType() -> u8;
        fn UCKeyTranslate(
            layout: *const c_void, keycode: u16, action: u16, modifiers: u32, keyboard: u32, options: u32,
            dead_state: *mut u32, max: usize, length: *mut usize, text: *mut u16,
        ) -> i32;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
        fn CFRelease(object: *const c_void);
    }

    const ACTION_DOWN: u16 = 0; // kUCKeyActionDown

    /// Whether the current layout has a dead key at `keycode` with these `NSEvent` modifier flags. Main thread only
    /// (the text input sources are): anywhere else the answer is no.
    pub(crate) fn is_dead(keycode: u16, flags: u64) -> bool {
        use objc::{class, msg_send, sel, sel_impl};
        // Shift, Caps Lock and Option, as `UCKeyTranslate` takes them (Carbon's modifiers >> 8).
        let modifiers = [(17, 2), (16, 4), (19, 8)].iter().filter(|(bit, _)| flags & (1 << bit) != 0).map(|(_, m)| m).sum();
        // SAFETY: the source is released after the last use of its layout data; the out buffers outlive the call,
        // and `max` is the text buffer's length.
        unsafe {
            let main: bool = msg_send![class!(NSThread), isMainThread];
            if !main {
                return false;
            }
            let source = TISCopyCurrentKeyboardLayoutInputSource();
            if source.is_null() {
                return false;
            }
            let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
            let (mut dead_state, mut length, mut text) = (0u32, 0usize, [0u16; 8]);
            let translated = !data.is_null()
                && UCKeyTranslate(
                    CFDataGetBytePtr(data).cast(), keycode, ACTION_DOWN, modifiers, LMGetKbdType().into(), 0,
                    &mut dead_state, text.len(), &mut length, text.as_mut_ptr(),
                ) == 0;
            CFRelease(source);
            translated && length == 0 && dead_state != 0
        }
    }
}

#[cfg(target_os = "macos")]
thread_local! {
    static KEYS: std::cell::RefCell<DeadKeys> = std::cell::RefCell::default();
}

/// [`DeadKeys::code`] of a key event no input method took, with its `NSEvent` modifier flags. Not with Cmd or Control:
/// a chord is the menu's or the page's shortcut, whatever the layout writes with it.
#[cfg(target_os = "macos")]
pub(crate) fn dead_key(keycode: u16, up: bool, text: &str, flags: u64) -> Option<&'static str> {
    let chord = flags & (1 << 18 | 1 << 20) != 0;
    KEYS.with(|keys| keys.borrow_mut().code(keycode, up, text, || !chord && layout::is_dead(keycode, flags)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const E: u16 = 14;

    #[test]
    fn a_dead_key_is_named_by_its_place_on_the_keyboard() {
        for (keycode, code) in [(E, "KeyE"), (45, "KeyN"), (32, "KeyU"), (34, "KeyI"), (50, "Backquote"), (24, "Equal")] {
            let mut keys = DeadKeys::default();
            assert_eq!(keys.code(keycode, false, "", || true), Some(code), "press {keycode}");
            assert_eq!(keys.code(keycode, true, "", || true), Some(code), "release {keycode}");
        }
    }

    /// What has no text and is not dead: keypad and Japanese keys (68, 93, 94, 95), volume keys sent as keys (73, 74),
    /// 127, a modifier (56, 58, 63) should one ever come as a key, and a writing key the layout leaves empty (Option+x
    /// on a Czech layout).
    #[test]
    fn a_key_without_text_that_is_not_dead_stays_out() {
        let mut keys = DeadKeys::default();
        for keycode in [68, 73, 74, 93, 94, 95, 127, 56, 58, 63, 36, 48, 49, 51, 53, 122, 126] {
            assert_eq!(keys.code(keycode, false, "", || true), None, "{keycode}");
            assert_eq!(keys.code(keycode, true, "", || true), None, "{keycode} up");
        }
        assert_eq!(keys.code(7, false, "", || false), None, "empty on the layout");
        assert_eq!(keys.code(7, true, "", || false), None);
    }

    #[test]
    fn a_key_with_text_is_never_dead_and_the_layout_is_not_asked() {
        let mut keys = DeadKeys::default();
        assert_eq!(keys.code(E, false, "e", || panic!("asked")), None);
        assert_eq!(keys.code(E, true, "e", || panic!("asked")), None);
    }

    /// In a field the press composes and never comes here; its release has no text either.
    #[test]
    fn a_release_whose_press_the_page_did_not_hear_stays_out() {
        let mut keys = DeadKeys::default();
        assert_eq!(keys.code(E, true, "", || true), None);
        // Option let go first: the release types "e", and the next bare release is not paired with the old press.
        assert_eq!(keys.code(E, false, "", || true), Some("KeyE"));
        assert_eq!(keys.code(E, true, "e", || true), None);
        assert_eq!(keys.code(E, true, "", || true), None);
    }

    #[test]
    fn held_keys_repeat_and_are_released_once() {
        let mut keys = DeadKeys::default();
        assert_eq!(keys.code(E, false, "", || true), Some("KeyE"));
        assert_eq!(keys.code(E, false, "", || true), Some("KeyE"), "repeat");
        assert_eq!(keys.code(45, false, "", || true), Some("KeyN"), "a second key held with it");
        assert_eq!(keys.code(E, true, "", || true), Some("KeyE"));
        assert_eq!(keys.code(E, true, "", || true), None);
        assert_eq!(keys.code(45, true, "", || true), Some("KeyN"));
    }
}
