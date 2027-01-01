//! Elements that have one id. The document's id table names one of them, the first that came; script's
//! `getElementById` and `#id` ask for the first in the tree, so the others are noted here.

use crate::{Document, Node, NodeId};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// By id, the elements that got it while the id table named another.
pub(crate) type SharedIds = HashMap<String, HashSet<NodeId>>;

/// More elements than this are not put in order: the tree is walked up to the first.
const FEW: usize = 16;

impl Document {
    /// `node` has the id `key`, and the id table does not say so.
    pub(crate) fn note_shared_id(&self, key: &str, node: &Rc<Node>) {
        let added = {
            let mut shared = self.shared_ids.borrow_mut();
            match shared.get_mut(key) {
                None => shared.insert(key.to_string(), HashSet::from([node.id])).is_none(),
                Some(others) if others.contains(&node.id) => false,
                Some(others) => {
                    // A look-up goes through all of them, so here the old ones go each time the list has doubled.
                    if others.len() >= FEW && others.len().is_power_of_two() {
                        others.retain(|id| self.still_has_id(*id, key));
                    }
                    others.insert(node.id)
                }
            }
        };
        if added {
            self.by_id_added();
        }
    }

    fn still_has_id(&self, node: NodeId, key: &str) -> bool {
        self.get_node(node).is_some_and(|n| n.get_attribute("id") == Some(key))
    }

    /// Drops the elements that are gone or have another id by now. Returns how many are left.
    pub(crate) fn prune_shared_ids(&self) -> usize {
        let mut left = 0;
        self.shared_ids.borrow_mut().retain(|key, others| {
            others.retain(|id| self.still_has_id(*id, key));
            left += others.len();
            !others.is_empty()
        });
        left
    }

    /// The first element of the document's tree with the id `key` (DOM §4.2.4), shadow trees left out. `None`
    /// when no element the document was told of has it there.
    pub fn first_element_with_id(&self, key: &str) -> Option<Rc<Node>> {
        self.first_in_tree(self.root(), key)
    }

    /// As [`Document::first_element_with_id`], of the tree `node` is in: the document's or a shadow tree.
    pub fn first_element_with_id_beside(&self, node: &Rc<Node>, key: &str) -> Option<Rc<Node>> {
        self.first_in_tree(&tree_root(node), key)
    }

    fn first_in_tree(&self, root: &Rc<Node>, key: &str) -> Option<Rc<Node>> {
        let held = self.get_element_by_id(key);
        let here = |n: &Rc<Node>| n.get_attribute("id") == Some(key) && Rc::ptr_eq(&tree_root(n), root);
        let shared = self.shared_ids.borrow();
        let Some(others) = shared.get(key) else {
            return held.filter(here);
        };
        let others = others.iter().filter_map(|id| self.get_node(*id));
        let mut found: Vec<Rc<Node>> = held.into_iter().chain(others).filter(here).collect();
        if found.len() > FEW {
            return first_under(root, key);
        }
        let first = found.iter().map(place).enumerate().min_by(|a, b| a.1.cmp(&b.1)).map(|(at, _)| at)?;
        Some(found.swap_remove(first))
    }
}

fn tree_root(node: &Rc<Node>) -> Rc<Node> {
    let mut at = node.clone();
    while let Some(parent) = at.parent() {
        at = parent;
    }
    at
}

/// Where a node stands: its place among its siblings, for each of its ancestors and itself, from the root down. In
/// this order a tree is read.
fn place(node: &Rc<Node>) -> Vec<usize> {
    let mut places = Vec::new();
    let mut at = node.clone();
    while let Some(parent) = at.parent() {
        places.push(parent.borrow_children().iter().position(|c| Rc::ptr_eq(c, &at)).unwrap_or(usize::MAX));
        at = parent;
    }
    places.reverse();
    places
}

fn first_under(node: &Rc<Node>, key: &str) -> Option<Rc<Node>> {
    let mut stack = vec![node.clone()];
    while let Some(at) = stack.pop() {
        if at.get_attribute("id") == Some(key) {
            return Some(at);
        }
        stack.extend(at.borrow_children().iter().rev().cloned());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noted(doc: &Document) -> usize {
        doc.shared_ids.borrow().values().map(HashSet::len).sum()
    }

    /// Copies with ids of their own leave nothing behind once they are gone, and what is still there stays noted.
    #[test]
    fn freed_copies_leave_the_note_of_shared_ids() {
        let doc = Document::parse_html("<body><i id=x></i><b id=x></b></body>").expect("html");
        for i in 0..6_000 {
            drop(doc.parse_fragment(&format!("<p id=item-{i}></p><p id=item-{i}></p>"), "div").expect("fragment"));
            if i % 100 == 99 {
                doc.clear_nursery();
            }
        }
        assert!(noted(&doc) < 1_100, "{} elements noted", noted(&doc));
        assert!(doc.elements_by_id.borrow().len() < 1_100);
        assert_eq!(doc.first_element_with_id("x").and_then(|n| n.tag_name().map(str::to_string)).as_deref(), Some("i"));
        doc.get_element_by_id("x").expect("i").remove_from_parent();
        assert_eq!(doc.first_element_with_id("x").and_then(|n| n.tag_name().map(str::to_string)).as_deref(), Some("b"));
    }

    /// Many elements with one id, all in the document: the note is not gone through at each new one.
    #[test]
    fn an_id_on_every_element_is_noted_in_few_passes() {
        let items: String = (0..5_000).map(|_| "<p id=x></p>").collect();
        let doc = Document::parse_html(&format!("<body>{items}</body>")).expect("html");
        assert_eq!(noted(&doc), 4_999);
        assert!(doc.by_id_kept.get() >= 1_024);
    }

    /// An id is looked for in the tree that asks: the same one may be in the document and in a shadow tree.
    #[test]
    fn an_id_in_a_shadow_tree_is_found_from_there_only() {
        let html = "<body><div><template shadowrootmode=open><b id=x></b><i id=y></i></template></div><p id=x></p></body>";
        let doc = Document::parse_html(html).expect("html");
        let host = doc.get_elements_by_tag_name("div").remove(0);
        let inside = host.shadow_root().expect("a shadow tree").children().remove(1);
        let tag = |found: Option<Rc<Node>>| found.and_then(|n| n.tag_name().map(str::to_string));
        assert_eq!(tag(doc.first_element_with_id("x")).as_deref(), Some("p"));
        assert_eq!(tag(doc.first_element_with_id("y")), None);
        assert_eq!(tag(doc.first_element_with_id_beside(&inside, "x")).as_deref(), Some("b"));
        assert_eq!(tag(doc.first_element_with_id_beside(&host, "x")).as_deref(), Some("p"));
    }
}
