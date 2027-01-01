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
    /// `node` got the id `key`, which another element holds in the id table.
    pub(crate) fn note_shared_id(&self, key: &str, node: &Rc<Node>) {
        let mut shared = self.shared_ids.borrow_mut();
        let Some(others) = shared.get_mut(key) else {
            shared.insert(key.to_string(), HashSet::from([node.id]));
            return;
        };
        if others.contains(&node.id) {
            return;
        }
        // Those that are gone or have another id by now, each time the list has doubled.
        if others.len() >= FEW && others.len().is_power_of_two() {
            others.retain(|id| self.get_node(*id).is_some_and(|n| n.get_attribute("id") == Some(key)));
        }
        others.insert(node.id);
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
