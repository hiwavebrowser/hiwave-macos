//! Which elements a document has to consider for `autofocus` (HTML 6.6.7 "autofocus candidates"): those with the
//! attribute when they went into it. The engine takes them when it can give the focus.

use super::{Node, NodeId};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

/// How many a document keeps until they are taken; the first that can have the focus gets it, so the rest rarely count.
const MOST: usize = 1000;

#[derive(Default)]
struct Candidates {
    /// By the address of a document's root, which the `Weak` keeps from being used again.
    documents: HashMap<usize, (Weak<Node>, Vec<NodeId>)>,
    /// At this many documents the freed ones go.
    sweep_at: usize,
}

thread_local! {
    static CANDIDATES: RefCell<Candidates> = RefCell::default();
    #[cfg(test)]
    static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn step() {
    #[cfg(test)]
    STEPS.with(|s| s.set(s.get() + 1));
}

/// `found` went into the document of `root`, in this order.
pub(super) fn note(root: &Rc<Node>, found: Vec<NodeId>) {
    CANDIDATES.with(|all| {
        let mut all = all.borrow_mut();
        let key = Rc::as_ptr(root) as usize;
        if all.documents.len() >= all.sweep_at && !all.documents.contains_key(&key) {
            all.documents.retain(|_, (root, _)| {
                step();
                root.strong_count() > 0
            });
            all.sweep_at = (all.documents.len() * 2).max(16);
        }
        let (_, list) = all.documents.entry(key).or_insert_with(|| (Rc::downgrade(root), Vec::new()));
        let room = MOST - list.len();
        list.extend(found.into_iter().take(room).inspect(|_| step()));
    });
}

/// The candidates of the document of `root` since the last call. One that went in twice counts where it did last.
pub(super) fn take(root: &Rc<Node>) -> Vec<NodeId> {
    let key = Rc::as_ptr(root) as usize;
    let Some((_, list)) = CANDIDATES.with(|all| all.borrow_mut().documents.remove(&key)) else { return Vec::new() };
    let mut seen = HashSet::new();
    let mut last: Vec<NodeId> = list.into_iter().rev().inspect(|_| step()).filter(|id| seen.insert(*id)).collect();
    last.reverse();
    last
}

#[cfg(test)]
#[path = "autofocus_tests.rs"]
mod tests;
