//! COVERED-WINDOW: a main window fully covered by other windows hides its pages, as Chrome 148
//! does (`docs/diagnostics/2026-12-21/hidden_tab_cft148.json`, `covered`: `visibilitychange`
//! about 1.4 s after covering, timers on 1 s wakes, no rAF). macOS tells the window
//! (`NSWindow.occlusionState`, `NSWindowDidChangeOcclusionStateNotification`); nothing polls.
//!
//! A window that is partly visible is not occluded in macOS's sense and stays shown. Uncovered,
//! the pages show at once; covered, only after [`COVERED_DELAY`], so a window passing behind
//! another for a moment never hides its pages. While the screen is being recorded or shared the
//! pages stay shown however covered the window is, and when that cannot be known covering
//! hides nothing.

use std::time::{Duration, Instant};

/// While covered past the delay, how often the loop asks again whether the screen is watched (a
/// share started after covering gets no occlusion report).
pub(crate) const WATCH_RECHECK: Duration = Duration::from_secs(1);

/// How long a window stays fully covered before its pages count as hidden. Chrome 148 measured
/// 1.4 s from the covering window taking focus to `visibilitychange` (receipt above).
pub(crate) const COVERED_DELAY: Duration = Duration::from_millis(1400);

/// The main window's covered state, from macOS's reports.
#[derive(Debug, Default)]
pub(crate) struct Occlusion {
    covered_since: Option<Instant>,
}

impl Occlusion {
    /// macOS reported the window's occlusion state: `visible` is whether any part of it is on
    /// screen. A repeated report of the same state keeps the first time.
    pub(crate) fn note(&mut self, visible: bool, now: Instant) {
        if visible {
            self.covered_since = None;
        } else if self.covered_since.is_none() {
            self.covered_since = Some(now);
        }
    }

    /// Whether the pages count as shown: not once the window has been fully covered for
    /// [`COVERED_DELAY`], unless the screen is `watched` (recorded or shared; `None`: unknown).
    pub(crate) fn shows(&self, now: Instant, watched: Option<bool>) -> bool {
        watched != Some(false) || self.covered_since.is_none_or(|at| now < at + COVERED_DELAY)
    }

    /// Whether the window is reported fully covered (the screen-watch check is only needed then).
    pub(crate) fn covered(&self) -> bool {
        self.covered_since.is_some()
    }

    /// When the event loop should look again: the delay's end, then every [`WATCH_RECHECK`].
    pub(crate) fn deadline(&self, now: Instant) -> Option<Instant> {
        let end = self.covered_since? + COVERED_DELAY;
        Some(if end > now { end } else { now + WATCH_RECHECK })
    }
}

/// macOS's `NSWindowOcclusionStateVisible`.
#[cfg(target_os = "macos")]
const OCCLUSION_VISIBLE: usize = 1 << 1;

/// Whether any part of `window` is on screen, per macOS.
#[cfg(target_os = "macos")]
pub(crate) fn window_on_screen(window: &tao::window::Window) -> bool {
    use objc::{msg_send, sel, sel_impl};
    use tao::platform::macos::WindowExtMacOS;
    let ns_window = window.ns_window() as cocoa::base::id;
    // SAFETY: `ns_window` is the live NSWindow tao owns for `window`, messaged on the main thread.
    let state: usize = unsafe { msg_send![ns_window, occlusionState] };
    state & OCCLUSION_VISIBLE != 0
}

/// Whether the screen is being recorded or shared, from WindowServer's screen-watcher flag, the
/// check Chrome's occlusion tracker on macOS uses; `None` when this macOS does not have it.
#[cfg(target_os = "macos")]
pub(crate) fn screen_watched() -> Option<bool> {
    use std::ffi::c_void;
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const std::ffi::c_char) -> *mut c_void;
    }
    const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
    // SAFETY: dlsym with a NUL-terminated name; the symbol, when present, is a C function with
    // no arguments returning a bool (CoreGraphics' private SPI, as Chrome declares it).
    unsafe {
        let f = dlsym(RTLD_DEFAULT, c"CGSIsScreenWatcherPresent".as_ptr());
        if f.is_null() {
            return None;
        }
        let f: extern "C" fn() -> bool = std::mem::transmute(f);
        Some(f())
    }
}

/// Call `changed` on the main thread whenever macOS reports a change in `window`'s occlusion.
/// The observer lives as long as the app: the main window is not closed before it exits.
#[cfg(target_os = "macos")]
pub(crate) fn observe(window: &tao::window::Window, changed: impl Fn() + 'static) {
    use cocoa::base::{id, nil};
    use cocoa::foundation::NSString;
    use objc::{class, msg_send, sel, sel_impl};
    use tao::platform::macos::WindowExtMacOS;
    let ns_window = window.ns_window() as id;
    let block = block::ConcreteBlock::new(move |_note: id| changed()).copy();
    // SAFETY: plain Foundation calls on the main thread; the centre copies the block and keeps
    // it with the observer token, which is never removed (see above).
    unsafe {
        let name = NSString::alloc(nil).init_str("NSWindowDidChangeOcclusionStateNotification");
        let center: id = msg_send![class!(NSNotificationCenter), defaultCenter];
        let _token: id = msg_send![center, addObserverForName: name object: ns_window queue: nil usingBlock: &*block];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partly_visible_window_stays_shown() {
        let now = Instant::now();
        let mut o = Occlusion::default();
        o.note(true, now);
        assert!(o.shows(now + Duration::from_secs(60), Some(false)));
        assert_eq!(o.deadline(now), None);
    }

    #[test]
    fn a_covered_window_hides_only_after_the_delay() {
        let now = Instant::now();
        let mut o = Occlusion::default();
        o.note(false, now);
        assert!(o.shows(now + COVERED_DELAY - Duration::from_millis(1), Some(false)));
        assert_eq!(o.deadline(now), Some(now + COVERED_DELAY));
        assert!(!o.shows(now + COVERED_DELAY, Some(false)));
        assert_eq!(o.deadline(now + COVERED_DELAY), Some(now + COVERED_DELAY + WATCH_RECHECK));
        // A repeated report does not restart the delay.
        o.note(false, now + Duration::from_secs(1));
        assert!(!o.shows(now + COVERED_DELAY, Some(false)));
    }

    #[test]
    fn uncovered_it_shows_at_once() {
        let now = Instant::now();
        let mut o = Occlusion::default();
        o.note(false, now);
        let later = now + Duration::from_secs(5);
        assert!(!o.shows(later, Some(false)));
        o.note(true, later);
        assert!(o.shows(later, Some(false)));
        assert_eq!(o.deadline(later), None);
    }

    #[test]
    fn covered_for_a_moment_it_never_hides() {
        let now = Instant::now();
        let mut o = Occlusion::default();
        o.note(false, now);
        o.note(true, now + Duration::from_millis(500));
        assert!(o.shows(now + Duration::from_secs(10), Some(false)));
    }

    #[test]
    fn while_the_screen_is_watched_or_that_is_unknown_covering_hides_nothing() {
        let now = Instant::now();
        let mut o = Occlusion::default();
        o.note(false, now);
        let later = now + Duration::from_secs(10);
        assert!(o.shows(later, Some(true)), "recorded or shared");
        assert!(o.shows(later, None), "cannot tell");
        assert!(!o.shows(later, Some(false)));
    }
}
