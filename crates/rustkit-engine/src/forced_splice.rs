//! FORCED-SPLICE (REBUILD-SUBTREE-LAYOUT, part 1): a geometry read forced after a write builds
//! only the elements written since the task's previous forced build and splices them into the
//! tree that build kept, instead of building the whole document again (cnn.com: 230 reads, each
//! a whole-page build of 2,354 elements after a one-headline `innerText` write).
//!
//! `RUSTKIT_FORCED_SPLICE`: `on` (default), `off` (every forced read builds in full, as before),
//! or `verify` (splice, then build in full beside it, compare the two box trees, count and log
//! the first difference, and answer from the full build; under `cfg(test)` a difference panics).

use std::cell::Cell;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Off,
    On,
    Verify,
}

pub(crate) fn mode_from(value: Option<&str>) -> Mode {
    match value {
        Some("off") | Some("0") => Mode::Off,
        Some("verify") => Mode::Verify,
        _ => Mode::On,
    }
}

thread_local! {
    static TEST_MODE: Cell<Option<Mode>> = const { Cell::new(None) };
}

pub(crate) fn mode() -> Mode {
    if let Some(mode) = TEST_MODE.with(Cell::get) {
        return mode;
    }
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| mode_from(std::env::var("RUSTKIT_FORCED_SPLICE").ok().as_deref()))
}

/// Run the current thread's forced reads under `mode` (tests); `None` goes back to the
/// environment's.
#[cfg(test)]
pub(crate) fn set_mode_for_test(mode: Option<Mode>) {
    TEST_MODE.with(|m| m.set(mode));
}
