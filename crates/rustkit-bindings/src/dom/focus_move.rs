//! The page's focus moved in a script task: what the move can restyle is a write like any other, so a read in the same
//! task sees it (Chrome 148: `tools/parity_oracle/focus_in_task_cases.json`).

use super::{note_mutation, DomHost, SharedDomHost};
use crate::{DirtyMark, DomDirty, Logged, MutationKind, MutationLog, MutationRecord, ScriptMutations, LAYER_PAINT};
use rustkit_dom::Node;
use rustkit_js::JsValue;
use std::cell::RefCell;
use std::rc::Rc;

/// What a move of the focus can restyle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FocusChange {
    /// Maybe anything: the page is styled anew.
    Anything,
    /// Of `rules` the page's rules may style themselves and what is in them differently; of `outline` only the
    /// outline every focused element has comes or goes.
    Of { rules: Vec<usize>, outline: Vec<usize> },
}

/// Tells the engine where the focus is now (a raw NodeId), or while it is nowhere, where it goes next, and answers what
/// that can restyle.
pub type FocusMoves = Rc<dyn Fn(Option<usize>, Option<usize>) -> FocusChange>;

/// The attribute name in a [`MutationKind::FormValue`] record of an element the move can restyle.
pub const FOCUS_RULES: &str = "focus";
/// ... and of one that only gains or loses its outline.
pub const FOCUS_OUTLINE: &str = "focus-outline";

/// `focus(gen, id, ofEngine, nextGen, nextId)`, null for nothing. Of a move of the engine's own only the place is noted.
pub(super) fn moved(h: &SharedDomHost, d: &DirtyMark, m: &RefCell<ScriptMutations>, l: &RefCell<MutationLog>, args: &[JsValue]) -> JsValue {
    let target = h.borrow().node(args).map(|n| n.id.raw());
    h.borrow_mut().focus_at = target;
    if !matches!(args.get(2), Some(JsValue::Boolean(true))) {
        let next = args.get(3..).and_then(|args| h.borrow().node(args).map(|n| n.id.raw()));
        tell(h, d, Some(m), l, (target, next));
    }
    JsValue::Null
}

fn tell(h: &SharedDomHost, d: &DirtyMark, m: Option<&RefCell<ScriptMutations>>, l: &RefCell<MutationLog>, to: (Option<usize>, Option<usize>)) {
    let Some(moves) = h.borrow().focus_moves.clone() else {
        return;
    };
    let (rules, outline) = match moves(to.0, to.1) {
        FocusChange::Anything => {
            d.mark(DomDirty::Style, "focus", Logged::No);
            return;
        }
        FocusChange::Of { rules, outline } => (rules, outline),
    };
    let record = |node: usize, what: &str| MutationRecord {
        node,
        kind: MutationKind::FormValue,
        attr: Some(what.to_string()),
        old: None,
        child: None,
        gap: None,
    };
    for (nodes, what) in [(&rules, FOCUS_RULES), (&outline, FOCUS_OUTLINE)] {
        for node in nodes {
            l.borrow_mut().push(record(*node, what));
        }
    }
    if rules.is_empty() && outline.is_empty() {
        return;
    }
    if let Some(m) = m {
        note_mutation(m, DomDirty::Style, MutationKind::FormValue, || "focus".to_string());
    }
    match rules.is_empty() {
        // No box moves for an outline: only the reads that see it wait for the style.
        true => d.mark_paint_style(DomDirty::Style, "focus", LAYER_PAINT, Logged::Yes),
        false => d.mark(DomDirty::Style, "focus", Logged::Yes),
    }
}

impl DomHost {
    /// Before a read: a focused element that left the document has lost the focus.
    pub(crate) fn follow_lost_focus(host: &SharedDomHost, dirty: &DirtyMark) {
        if !dirty.written_since_layout() {
            return;
        }
        let log = {
            let h = host.borrow();
            let Some(raw) = h.focus_at else {
                return;
            };
            let Some(document) = h.document.as_ref() else {
                return;
            };
            if document.get_node(rustkit_dom::NodeId::new(raw)).is_some_and(|n| reaches(n, document.root())) {
                return;
            }
            h.mutation_log.clone()
        };
        host.borrow_mut().focus_at = None;
        if let Some(log) = log {
            tell(host, dirty, None, &log, (None, None));
        }
    }
}

fn reaches(mut node: Rc<Node>, root: &Rc<Node>) -> bool {
    loop {
        if Rc::ptr_eq(&node, root) {
            return true;
        }
        match node.parent().or_else(|| node.shadow_host()) {
            Some(up) => node = up,
            None => return false,
        }
    }
}
