//! The Content Security Policies a document's `<meta>`s bring (CSP 3 §3.3): one for each
//! `<meta http-equiv=Content-Security-Policy>` that went into its head, in that order, and no policy twice.
//! One stays when its meta goes, as in Chrome 148 (tools/parity_oracle/frame_load_cases.json).

use super::{Node, NodeType};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

thread_local! {
    /// By the address of a document's root, which the `Weak` keeps from being used again. Few documents have one.
    static POLICIES: RefCell<HashMap<usize, (Weak<Node>, Vec<String>)>> = RefCell::default();
    /// Whether the parser of a whole page puts a node in now.
    static PARSER: Cell<bool> = const { Cell::new(false) };
}

/// `insert` is the parser's. What it puts under a `<template>` is that template's contents, which are in no
/// document. They leave the tree before a script runs: what is put under a template later is its child as any
/// element's, and counts.
pub(super) fn by_parser<R>(insert: impl FnOnce() -> R) -> R {
    let before = PARSER.replace(true);
    let out = insert();
    PARSER.set(before);
    out
}

/// Whether what is under `node` is the contents of a `<template>`.
pub(super) fn holds_contents(node: &Node) -> bool {
    PARSER.get()
        && matches!(&node.node_type, NodeType::Element { tag_name, namespace, .. }
            if tag_name == "template" && namespace == "http://www.w3.org/1999/xhtml")
}

/// Whether a child of `node` is in the contents of a `<template>`.
pub(super) fn in_contents(node: &Rc<Node>) -> bool {
    PARSER.get() && std::iter::successors(Some(node.clone()), |at| at.parent()).any(|at| holds_contents(&at))
}

/// The content of an HTML `<meta http-equiv=Content-Security-Policy>`, wherever it is.
pub(super) fn policy_of(node: &NodeType) -> Option<&str> {
    match node {
        NodeType::Element { tag_name, attributes, namespace }
            if tag_name.eq_ignore_ascii_case("meta")
                && matches!(namespace.as_str(), "" | "http://www.w3.org/1999/xhtml")
                && attributes.get("http-equiv").is_some_and(|n| n.eq_ignore_ascii_case("content-security-policy")) =>
        {
            attributes.get("content").map(|content| &**content)
        }
        _ => None,
    }
}

/// `node` is in the document of `root`: the policy it brings, which it does only in a head.
pub(super) fn note(root: &Rc<Node>, node: &Rc<Node>) {
    let Some(policy) = policy_of(&node.node_type) else { return };
    let mut above = node.parent();
    while let Some(at) = above {
        if at.tag_name().is_some_and(|tag| tag.eq_ignore_ascii_case("head")) {
            return POLICIES.with(|all| {
                let mut all = all.borrow_mut();
                let key = Rc::as_ptr(root) as usize;
                if !all.contains_key(&key) {
                    all.retain(|_, (root, _)| root.strong_count() > 0);
                }
                let list = &mut all.entry(key).or_insert_with(|| (Rc::downgrade(root), Vec::new())).1;
                if !list.iter().any(|known| known == policy) {
                    list.push(policy.to_string());
                }
            });
        }
        above = at.parent();
    }
}

/// The policies of the document of `root` so far.
pub(super) fn of(root: &Rc<Node>) -> Vec<String> {
    POLICIES.with(|all| all.borrow().get(&(Rc::as_ptr(root) as usize)).map(|(_, list)| list.clone()).unwrap_or_default())
}

#[cfg(test)]
#[path = "meta_csp_tests.rs"]
mod tests;
