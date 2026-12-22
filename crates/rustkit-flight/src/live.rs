//! Live counts: how many documents, script realms, nodes and requests exist now, for the memory
//! tests ("after N navigations one document is alive"). A type is counted by holding a [`Live`].
//! Without the `live-counts` feature (the shipped app) a `Live` has no size and does nothing.

/// What is counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum What {
    /// A DOM document.
    Document,
    /// A DOM node, attached or not.
    Node,
    /// What a page's realm holds of its document: alive while the realm is, a frame's included.
    Realm,
    /// A JavaScript runtime, one per page.
    Runtime,
    /// A network request that has not finished or been dropped.
    Request,
}

/// Whether the counts are compiled into this build.
pub const COMPILED_IN: bool = cfg!(feature = "live-counts");

/// Every kind with its name, in the order of [`totals`].
pub const KINDS: [(What, &str); 5] = [
    (What::Document, "documents"),
    (What::Node, "nodes"),
    (What::Realm, "realms"),
    (What::Runtime, "runtimes"),
    (What::Request, "requests"),
];

#[cfg(feature = "live-counts")]
mod imp {
    use super::{What, KINDS};
    use std::cell::Cell;
    use std::sync::atomic::{AtomicI64, Ordering};

    static TOTAL: [AtomicI64; KINDS.len()] = [const { AtomicI64::new(0) }; KINDS.len()];
    thread_local! {
        static HERE: [Cell<i64>; KINDS.len()] = const { [const { Cell::new(0) }; KINDS.len()] };
    }

    pub(super) fn add(what: What, by: i64) {
        TOTAL[what as usize].fetch_add(by, Ordering::Relaxed);
        // A value dropped as its thread ends finds the cells gone.
        let _ = HERE.try_with(|here| here[what as usize].set(here[what as usize].get() + by));
    }

    pub(super) fn total(what: What) -> i64 {
        TOTAL[what as usize].load(Ordering::Relaxed)
    }

    pub(super) fn on_this_thread(what: What) -> i64 {
        HERE.with(|here| here[what as usize].get())
    }
}

/// Counts one `WHAT` (a [`What`] as a number) from when it is made until it is dropped.
#[derive(Debug)]
pub struct Live<const WHAT: usize>(());

pub type LiveDocument = Live<{ What::Document as usize }>;
pub type LiveNode = Live<{ What::Node as usize }>;
pub type LiveRealm = Live<{ What::Realm as usize }>;
pub type LiveRuntime = Live<{ What::Runtime as usize }>;
pub type LiveRequest = Live<{ What::Request as usize }>;

impl<const WHAT: usize> Default for Live<WHAT> {
    #[inline]
    fn default() -> Self {
        #[cfg(feature = "live-counts")]
        imp::add(KINDS[WHAT].0, 1);
        Self(())
    }
}

#[cfg(feature = "live-counts")]
impl<const WHAT: usize> Drop for Live<WHAT> {
    fn drop(&mut self) {
        imp::add(KINDS[WHAT].0, -1);
    }
}

/// How many `what` are alive in the process; 0 without the feature.
pub fn total(what: What) -> i64 {
    #[cfg(feature = "live-counts")]
    return imp::total(what);
    #[cfg(not(feature = "live-counts"))]
    {
        let _ = what;
        0
    }
}

/// How many `what` made on this thread are alive, for a test that shares its process with others.
/// Only for what stays on one thread (not [`What::Request`]).
pub fn on_this_thread(what: What) -> i64 {
    #[cfg(feature = "live-counts")]
    return imp::on_this_thread(what);
    #[cfg(not(feature = "live-counts"))]
    {
        let _ = what;
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_value_counts_until_it_is_dropped() {
        let before = on_this_thread(What::Document);
        let one = LiveDocument::default();
        let two = LiveDocument::default();
        let made = if COMPILED_IN { 2 } else { 0 };
        assert_eq!(on_this_thread(What::Document), before + made);
        drop((one, two));
        assert_eq!(on_this_thread(What::Document), before);
    }

    #[test]
    fn a_live_value_has_no_size() {
        assert_eq!(std::mem::size_of::<LiveNode>(), 0);
    }
}
