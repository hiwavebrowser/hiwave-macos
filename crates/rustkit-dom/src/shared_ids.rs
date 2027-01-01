//! Elements that have one id. The document's id table names one of them, the first that came; script's
//! `getElementById` and `#id` ask for the first in the tree, so the others are noted here, and who was first.

use crate::{arrivals, child_index, Document, Node, NodeId};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// By id, who shares it.
pub(crate) type SharedIds = HashMap<String, Sharers>;

#[derive(Default)]
pub(crate) struct Sharers {
    /// The elements that got the id while the id table named another.
    others: HashSet<NodeId>,
    firsts: Firsts,
}

/// The first elements of an id in the document's tree, in its order and with none left out between them, as they were
/// at the time `at` (`arrivals`). Empty: not known.
#[derive(Default)]
struct Firsts {
    nodes: Vec<NodeId>,
    at: u64,
}

/// So many are remembered at most. A walk finds one; those after it are the ones that were first before another came.
const FIRSTS: usize = 4;

/// More elements than this are not put in order: the tree is walked up to the first.
const FEW: usize = 16;

impl Document {
    /// `node` has the id `key`, and the id table does not say so.
    pub(crate) fn note_shared_id(&self, key: &str, node: &Rc<Node>) {
        let added = {
            let mut shared = self.shared_ids.borrow_mut();
            match shared.get_mut(key) {
                None => {
                    let others = HashSet::from([node.id]);
                    shared.insert(key.to_string(), Sharers { others, ..Default::default() }).is_none()
                }
                Some(Sharers { others, .. }) if others.contains(&node.id) => false,
                Some(Sharers { others, .. }) => {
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
        self.shared_ids.borrow_mut().retain(|key, Sharers { others, .. }| {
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
        let mut shared = self.shared_ids.borrow_mut();
        let Some(Sharers { others, firsts }) = shared.get_mut(key) else {
            return held.filter(here);
        };
        let of_document = Rc::ptr_eq(root, self.root());
        if let Some(first) = of_document.then(|| self.first_remembered(firsts, key)).flatten() {
            return Some(first);
        }
        let others = others.iter().filter_map(|id| self.get_node(*id));
        let mut found: Vec<Rc<Node>> = held.into_iter().chain(others).filter(here).collect();
        let first = if found.len() > FEW {
            first_under(root, key)
        } else {
            let first = found.iter().map(place).enumerate().min_by(|a, b| a.1.cmp(&b.1)).map(|(at, _)| at);
            first.map(|at| found.swap_remove(at))
        };
        if of_document {
            *firsts = Firsts { nodes: first.iter().map(|n| n.id).collect(), at: arrivals::follow() };
        }
        first
    }

    /// The first element with the id `key`, if that can be said from who was first and who has come since.
    fn first_remembered(&self, firsts: &mut Firsts, key: &str) -> Option<Rc<Node>> {
        let Firsts { nodes, at } = firsts;
        if nodes.is_empty() {
            return None;
        }
        let Some(arrived) = arrivals::since(*at) else {
            nodes.clear();
            return None;
        };
        let stays = |id: &NodeId| self.get_node(*id).filter(|n| n.get_attribute("id") == Some(key) && !self.moved_since(n, *at));
        if arrived.is_empty() {
            let gone = nodes.iter().take_while(|id| stays(id).is_none()).count();
            nodes.drain(..gone);
            return nodes.first().and_then(|id| self.get_node(*id));
        }
        let mut known: Vec<Rc<Node>> = nodes.iter().filter_map(stays).collect();
        for arrival in arrived {
            let (Some(node), Some(last)) = (self.get_node(arrival.node), known.last()) else { continue };
            // Behind the last one that is known there may be others nobody knows of.
            if !Rc::ptr_eq(&tree_root(&node), self.root()) || place(&node) >= place(last) {
                continue;
            }
            let new = match arrival.inserted {
                true => under(&node, key, FIRSTS),
                false => Vec::from_iter(Some(node).filter(|n| n.get_attribute("id") == Some(key))),
            };
            known.extend(new);
            known.sort_by_cached_key(place);
            known.dedup_by_key(|n| n.id);
            known.truncate(FIRSTS);
        }
        *nodes = known.iter().map(|n| n.id).collect();
        *at = arrivals::follow();
        known.into_iter().next()
    }

    /// Whether `node`, which was in the document's tree at `at`, or an ancestor of it was inserted or removed after
    /// that. A removed ancestor may be freed by now: then the way up ends below the document.
    fn moved_since(&self, node: &Rc<Node>, at: u64) -> bool {
        let mut on = node.clone();
        loop {
            if on.connection_generation.get() > at {
                return true;
            }
            let Some(above) = on.parent() else { return !Rc::ptr_eq(&on, self.root()) };
            on = above;
        }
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
        places.push(child_index(&parent.borrow_children(), &at).unwrap_or(usize::MAX));
        at = parent;
    }
    places.reverse();
    places
}

fn first_under(root: &Rc<Node>, key: &str) -> Option<Rc<Node>> {
    #[cfg(test)]
    tests::WALKS.with(|walks| walks.set(walks.get() + 1));
    under(root, key, 1).pop()
}

/// The first `most` elements with the id `key` among `node` and what it holds.
fn under(node: &Rc<Node>, key: &str, most: usize) -> Vec<Rc<Node>> {
    let (mut found, mut stack) = (Vec::new(), vec![node.clone()]);
    while let Some(at) = stack.pop().filter(|_| found.len() < most) {
        stack.extend(at.borrow_children().iter().rev().cloned());
        if at.get_attribute("id") == Some(key) {
            found.push(at);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NodeType, ShadowRootInit};
    use std::cell::Cell;

    thread_local! {
        /// How often the whole tree was walked for an id.
        pub(super) static WALKS: Cell<usize> = const { Cell::new(0) };
    }

    fn walks() -> usize {
        WALKS.with(Cell::get)
    }

    fn noted(doc: &Document) -> usize {
        doc.shared_ids.borrow().values().map(|sharers| sharers.others.len()).sum()
    }

    /// Writes one attribute, as script does.
    fn write(doc: &Document, node: NodeId, name: &str, value: &str) {
        let mut data = doc.get_node(node).expect("node").node_type.clone();
        if let NodeType::Element { attributes, .. } = &mut data {
            attributes.insert(name.to_string(), value.to_string());
        }
        doc.replace_node_data(node, data).expect("written");
    }

    fn page_of_many() -> Document {
        let items: String = (0..1_000).map(|i| format!("<p id=x title={i}></p>")).collect();
        Document::parse_html(&format!("<body><div id=top></div><div id=many>{items}</div><div id=end></div></body>")).expect("html")
    }

    /// An element with the id of a thousand others comes and goes, in front of them and behind, and is looked for each
    /// time: the tree is walked once, for the first look-up.
    #[test]
    fn the_first_of_many_is_remembered() {
        let doc = page_of_many();
        let many = doc.get_element_by_id("many").expect("many");
        let first = many.children().remove(0);
        let own = doc.parse_fragment("<p id=x></p>", "div").expect("fragment").remove(0);
        let found = || doc.first_element_with_id("x").map(|n| n.id);
        assert_eq!(found(), Some(first.id));
        let before = walks();
        for _ in 0..300 {
            many.insert_before(own.clone(), first.clone());
            assert_eq!(found(), Some(own.id));
            own.remove_from_parent();
            assert_eq!(found(), Some(first.id));
            many.append_child(own.clone());
            assert_eq!(found(), Some(first.id));
            own.remove_from_parent();
            assert_eq!(found(), Some(first.id));
        }
        assert_eq!(walks() - before, 0);
        // The first one goes: one walk for the next one.
        first.remove_from_parent();
        assert_eq!(found(), Some(many.children()[0].id));
        assert_eq!(found(), Some(many.children()[0].id));
        assert_eq!(walks() - before, 1);
    }

    /// What is carried along: an ancestor goes in front of the first, out of the tree, and into a shadow tree.
    #[test]
    fn a_moved_ancestor_brings_its_ids_along() {
        let doc = page_of_many();
        let [top, many, end] = ["top", "many", "end"].map(|id| doc.get_element_by_id(id).expect("element"));
        let first = many.children()[0].id;
        let found = || doc.first_element_with_id("x").map(|n| n.id);
        assert_eq!(found(), Some(first));
        let inner = "<section><div><b id=x></b><b id=x></b></div></section>";
        let carrier = doc.parse_fragment(inner, "div").expect("fragment").remove(0);
        let carried = carrier.children()[0].children()[0].id;
        end.append_child(carrier.clone());
        assert_eq!(found(), Some(first), "behind");
        carrier.remove_from_parent();
        top.append_child(carrier.clone());
        assert_eq!(found(), Some(carried), "in front");
        // A write makes another node of it, with the same number.
        write(&doc, carried, "class", "c");
        assert_eq!(found(), Some(carried), "written");
        carrier.remove_from_parent();
        assert_eq!(found(), Some(first), "out of the tree");
        let shadow = doc.attach_shadow(&top, ShadowRootInit::open()).expect("a shadow tree");
        shadow.append_child(carrier.clone());
        assert_eq!(found(), Some(first), "in a shadow tree");
        write(&doc, top.id, "id", "x");
        assert_eq!(found(), Some(top.id), "an id written in front");
        write(&doc, top.id, "id", "y");
        assert_eq!(found(), Some(first), "and written over");
    }

    /// Only the container is told that it was removed. Once it is freed, nothing above an element in it that is still
    /// held tells of it.
    #[test]
    fn what_was_in_a_freed_container_is_not_found() {
        let doc = Document::parse_html("<body><div><p id=x></p></div><p id=x title=second></p></body>").expect("html");
        let first = doc.first_element_with_id("x").expect("the first");
        first.parent().expect("its container").remove_from_parent();
        drop(crate::take_detached());
        doc.clear_nursery();
        assert!(first.parent().is_none(), "the container is freed");
        let found = doc.first_element_with_id("x").expect("the second");
        assert_eq!(found.get_attribute("title"), Some("second"));
    }

    /// An element with an id of its own shares it with nobody, whoever made it.
    #[test]
    fn an_id_of_its_own_is_not_noted_as_shared() {
        let html = "<body><div><template shadowrootmode=open><b id=in></b></template></div><p id=out></p></body>";
        let doc = Document::parse_html(html).expect("html");
        // The one in the shadow tree is in the note only, and no longer in the table.
        assert_eq!(doc.shared_ids.borrow().keys().collect::<Vec<_>>(), ["in"]);
    }

    /// Random turns: whatever moves, comes, goes or is renamed between two look-ups, the answer is the walk's.
    #[test]
    fn the_remembered_first_is_the_one_a_walk_finds() {
        for seed in 1..=40_u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut next = |below: usize| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 20) as usize % below
            };
            // On every other page so many share the id that they are not put in order.
            let html: String = (0..if seed % 2 == 0 { 60 } else { 8 }).map(|_| "<div><p id=x></p><i></i></div>").collect();
            let doc = Document::parse_html(&format!("<body>{html}</body>")).expect("html");
            let body = doc.body().expect("body").id;
            let mut all = Vec::new();
            doc.body().expect("body").children().iter().for_each(|div| all.extend([div.id, div.children()[0].id, div.children()[1].id]));
            let node = |id: NodeId| doc.get_node(id).expect("node");
            // Some are held, so that they can come back from outside the tree. The others are freed there.
            let mut held: Vec<Rc<Node>> = all.iter().filter(|_| next(3) == 0).map(|id| node(*id)).collect();
            let shadow = doc.attach_shadow(&node(all[0]), ShadowRootInit::open()).expect("a shadow tree");
            for turn in 0..600 {
                let free = || {
                    drop(crate::take_detached());
                    doc.clear_nursery();
                };
                let alive = |id: &NodeId| doc.get_node(*id).is_some();
                let Some(id) = Some(all[1 + next(all.len() - 1)]).filter(alive) else { continue };
                match next(10) {
                    0..=2 => {
                        let Some(to) = Some([body, all[next(all.len())], shadow.id][next(8).min(2)]).filter(alive) else { continue };
                        let mut up = Some(node(to));
                        while let Some(at) = up.clone().filter(|at| at.id != id) {
                            up = at.parent().or_else(|| at.shadow_host());
                        }
                        if up.is_none() {
                            let (to, moved) = (if to == shadow.id { shadow.clone() } else { node(to) }, node(id));
                            moved.remove_from_parent();
                            let children = to.children();
                            match children.get(next(children.len() + 1)) {
                                Some(before) => to.insert_before(moved, before.clone()),
                                None => to.append_child(moved),
                            }
                        }
                    }
                    3 => {
                        node(id).remove_from_parent();
                        if next(2) == 0 {
                            free();
                        }
                    }
                    // New ones come for those that were freed.
                    7 | 8 => {
                        let div = doc.parse_fragment("<div><p id=x></p></div>", "div").expect("fragment").remove(0);
                        let (p, body) = (div.children().remove(0), node(body));
                        match body.children().into_iter().nth(next(4)) {
                            Some(before) => body.insert_before(div.clone(), before),
                            None => body.append_child(div.clone()),
                        }
                        all.extend([div.id, p.id]);
                        held.extend(Some(p).filter(|_| next(2) == 0));
                    }
                    4 => write(&doc, id, "id", "x"),
                    5 => write(&doc, id, "id", "y"),
                    6 => write(&doc, id, "class", "c"),
                    _ => {
                        for child in doc.parse_fragment(&"<u id=z></u>".repeat(next(2 * arrivals::KEPT)), "div").expect("fragment") {
                            node(id).append_child(child.clone());
                            child.remove_from_parent();
                        }
                    }
                }
                if next(3) > 0 {
                    let found = doc.first_element_with_id("x").map(|n| n.id);
                    assert_eq!(found, under(doc.root(), "x", 1).first().map(|n| n.id), "seed {seed}, turn {turn}");
                }
            }
        }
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
