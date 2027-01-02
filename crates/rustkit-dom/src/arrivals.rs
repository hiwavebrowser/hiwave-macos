//! Which elements with an id came into a tree or got their id lately, on this thread. A document that remembers the
//! first element of an id (`shared_ids`) goes through them at the next look-up; an insertion knows no document.

use crate::{last_event, next_event, Node, NodeId};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

/// More than these are not kept: who asks about older ones walks the tree again.
pub(crate) const KEPT: usize = 128;

#[derive(Clone, Copy)]
pub(crate) struct Arrival {
    at: u64,
    pub(crate) node: NodeId,
    /// It was inserted, so what it holds came too. Else only its own id is new.
    pub(crate) inserted: bool,
}

thread_local! {
    /// Nobody remembers an element yet: nothing is noted.
    static ASKED: Cell<bool> = const { Cell::new(false) };
    /// The latest ones, and when the last one was that is not among them any more.
    static LATEST: RefCell<(VecDeque<Arrival>, u64)> = const { RefCell::new((VecDeque::new(), 0)) };
}

/// From now on arrivals are noted. Returns the time [`since`] can be asked about.
pub(crate) fn follow() -> u64 {
    ASKED.with(|asked| asked.set(true));
    last_event()
}

/// `node` was inserted somewhere.
pub(crate) fn inserted(node: &Rc<Node>) {
    if ASKED.with(Cell::get) && (has_id(node) || !node.children.borrow().is_empty()) {
        note(node.id, true);
    }
}

/// `node` has another id than before.
pub(crate) fn renamed(node: &Rc<Node>) {
    if ASKED.with(Cell::get) && has_id(node) {
        note(node.id, false);
    }
}

fn has_id(node: &Node) -> bool {
    node.get_attribute("id").is_some_and(|id| !id.is_empty())
}

fn note(node: NodeId, inserted: bool) {
    let at = next_event();
    LATEST.with(|latest| {
        let (arrivals, lost) = &mut *latest.borrow_mut();
        if arrivals.len() == KEPT {
            *lost = arrivals.pop_front().map_or(*lost, |old| old.at);
        }
        arrivals.push_back(Arrival { at, node, inserted });
    });
}

/// Who arrived after `at`. `None`: too many to say.
pub(crate) fn since(at: u64) -> Option<Vec<Arrival>> {
    LATEST.with(|latest| {
        let (arrivals, lost) = &*latest.borrow();
        let new = arrivals.iter().rev().take_while(|arrival| arrival.at > at).count();
        (*lost <= at).then(|| arrivals.iter().skip(arrivals.len() - new).copied().collect())
    })
}
