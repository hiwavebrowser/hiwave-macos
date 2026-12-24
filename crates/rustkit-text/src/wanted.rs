//! Which web fonts text has asked for.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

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
