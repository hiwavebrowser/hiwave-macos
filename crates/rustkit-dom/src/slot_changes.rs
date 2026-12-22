//! Which slots are owed a `slotchange` (DOM §4.2.2.5 "signal a slot change").
//!
//! The standard keeps each slot's assigned nodes and compares them at every change. Here assignment is computed when it is
//! read (`shadow.rs`), so a tree write only notes the shadow root it may concern, and [`Document::take_slot_changes`]
//! compares that root's slots with what they held when it last looked. A write notes nothing until the thread's first shadow
//! root, and one that touches no host, slot or slotted child costs a few checks.

use super::shadow::{is_slottable, slottable_name};
use super::{Document, Node, NodeId, NodeType};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

/// What happened under one shadow root (or to its host's children) since the last look.
struct Touched {
    root: Weak<Node>,
    /// Slot names a host's child came to or left: that slot is signalled even when it ends with the nodes it had.
    names: Vec<String>,
    /// Slots taken out of the tree.
    removed: Vec<NodeId>,
    /// Slots whose own children, the fallback content, changed.
    fallback: Vec<NodeId>,
    /// Slots `assign()` gave another list.
    assigned: Vec<NodeId>,
}

/// A shadow root's slots in tree order, with their assigned nodes.
type Slots = Vec<(NodeId, Vec<NodeId>)>;

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static TOUCHED: RefCell<Vec<Touched>> = const { RefCell::new(Vec::new()) };
    /// By the root's address, which its `Weak` proves is still that root's.
    static SEEN: RefCell<HashMap<usize, (Weak<Node>, Slots)>> = RefCell::new(HashMap::new());
    /// What `slot.assign()` gave each slot of a shadow root, keyed as `SEEN`.
    static MANUAL: RefCell<HashMap<usize, (Weak<Node>, Slots)>> = RefCell::new(HashMap::new());
}

fn key_of(root: &Rc<Node>) -> usize {
    Rc::as_ptr(root) as usize
}

/// A new entry for `root`; entries of roots that are gone go when the map has doubled.
fn keep(map: &mut HashMap<usize, (Weak<Node>, Slots)>, root: &Rc<Node>, slots: Slots) {
    if map.len() >= 64 && map.len().is_power_of_two() {
        map.retain(|_, (held, _)| held.strong_count() > 0);
    }
    map.insert(key_of(root), (Rc::downgrade(root), slots));
}

fn entry(map: &HashMap<usize, (Weak<Node>, Slots)>, root: &Rc<Node>) -> Slots {
    let found = map.get(&key_of(root)).filter(|(held, _)| std::ptr::eq(held.as_ptr(), Rc::as_ptr(root)));
    found.map(|(_, slots)| slots.clone()).unwrap_or_default()
}

/// `slot.assign(nodes)` (HTML §4.12.4): `slot` is the one slot of its tree with these nodes. They show only under
/// `slotAssignment: "manual"`, and only those that are the host's children.
pub fn assign_nodes(slot: &Rc<Node>, nodes: &[NodeId]) {
    let Some(root) = slot.containing_shadow_root() else { return };
    let mut lists = MANUAL.with(|map| entry(&map.borrow(), &root));
    let mut list: Vec<NodeId> = Vec::new();
    for id in nodes {
        if !list.contains(id) {
            list.push(*id);
        }
    }
    let before = lists.iter().position(|(id, _)| *id == slot.id).map(|at| lists.remove(at).1).unwrap_or_default();
    for (_, other) in &mut lists {
        other.retain(|id| !list.contains(id));
    }
    crate::note_mutation();
    let changed = before != list;
    lists.push((slot.id, list));
    MANUAL.with(|map| keep(&mut map.borrow_mut(), &root, lists));
    touch(&root, |t| {
        if changed {
            t.assigned.push(slot.id);
        }
    });
}

/// The nodes `assign()` gave `slot` that are children of `host` now, in the order given.
pub(crate) fn manually_assigned(root: &Rc<Node>, host: &Rc<Node>, slot: NodeId) -> Vec<Rc<Node>> {
    let lists = MANUAL.with(|map| entry(&map.borrow(), root));
    let Some((_, list)) = lists.into_iter().find(|(id, _)| *id == slot) else { return Vec::new() };
    let children = host.children();
    list.iter().filter_map(|id| children.iter().find(|child| child.id == *id).cloned()).collect()
}

/// The slot of `root`'s tree that `assign()` gave `node` to.
pub(crate) fn manual_slot_of(root: &Rc<Node>, node: NodeId) -> Option<Rc<Node>> {
    let lists = MANUAL.with(|map| entry(&map.borrow(), root));
    let (slot, _) = lists.into_iter().find(|(_, list)| list.contains(&node))?;
    slots_in(root).into_iter().find(|found| found.id == slot)
}

/// This thread has a shadow root.
pub(crate) fn arm() {
    ARMED.with(|armed| armed.set(true));
}

fn touch(root: &Rc<Node>, how: impl FnOnce(&mut Touched)) {
    TOUCHED.with(|list| {
        let mut list = list.borrow_mut();
        let at = match list.iter().position(|t| std::ptr::eq(t.root.as_ptr(), Rc::as_ptr(root))) {
            Some(at) => at,
            None => {
                list.push(Touched { root: Rc::downgrade(root), names: Vec::new(), removed: Vec::new(), fallback: Vec::new(), assigned: Vec::new() });
                list.len() - 1
            }
        };
        if let Some(touched) = list.get_mut(at) {
            how(touched);
        }
    });
}

fn add_name(touched: &mut Touched, name: &str) {
    if !touched.names.iter().any(|n| n == name) {
        touched.names.push(name.to_string());
    }
}

/// The slots in `node`'s subtree, itself included. Not in nested shadow trees.
fn slots_in(node: &Rc<Node>) -> Vec<Rc<Node>> {
    let mut found = Vec::new();
    let mut pending = vec![node.clone()];
    while let Some(node) = pending.pop() {
        pending.extend(node.children().into_iter().rev());
        if node.is_slot() {
            found.push(node);
        }
    }
    found
}

/// A child's place under a host, or under a slot, changed.
fn note_child(parent: &Rc<Node>, child: &Rc<Node>) {
    if let Some(root) = parent.shadow_root() {
        if is_slottable(child) {
            touch(&root, |t| add_name(t, slottable_name(child)));
        }
    }
    if parent.is_slot() {
        if let Some(root) = parent.containing_shadow_root() {
            touch(&root, |t| t.fallback.push(parent.id));
        }
    }
}

pub(crate) fn note_inserted(parent: &Rc<Node>, child: &Rc<Node>) {
    if !ARMED.with(Cell::get) {
        return;
    }
    note_child(parent, child);
    if !slots_in(child).is_empty() {
        if let Some(root) = parent.containing_shadow_root() {
            touch(&root, |_| {});
        }
    }
}

/// Before `child` leaves `parent`.
pub(crate) fn note_removed(parent: &Rc<Node>, child: &Rc<Node>) {
    if !ARMED.with(Cell::get) {
        return;
    }
    note_child(parent, child);
    let slots = slots_in(child);
    if !slots.is_empty() {
        if let Some(root) = parent.containing_shadow_root() {
            touch(&root, |t| t.removed.extend(slots.iter().map(|s| s.id)));
        }
    }
}

/// Before `old`'s data becomes `new`: a `slot` attribute on a host's child, or a slot's `name`.
pub(crate) fn note_data(old: &Rc<Node>, new: &NodeType) {
    if !ARMED.with(Cell::get) {
        return;
    }
    let NodeType::Element { attributes, .. } = new else { return };
    let after = |name: &str| attributes.get(name).map(String::as_str).unwrap_or("");
    let (was, is) = (slottable_name(old), after("slot"));
    if was != is {
        if let Some(root) = old.parent().and_then(|parent| parent.shadow_root()) {
            touch(&root, |t| {
                add_name(t, was);
                add_name(t, is);
            });
        }
    }
    if old.is_slot() && old.get_attribute("name").unwrap_or("") != after("name") {
        if let Some(root) = old.containing_shadow_root() {
            touch(&root, |_| {});
        }
    }
}

fn is_manual(root: &Rc<Node>) -> bool {
    root.shadow_root_init().is_some_and(|init| init.manual_slot_assignment)
}

/// `root`'s slots in tree order with their names and assigned nodes: a host's child goes to the first slot of its name.
fn assignment(root: &Rc<Node>) -> Vec<(NodeId, String, Vec<NodeId>)> {
    let mut slots: Vec<(NodeId, String, Vec<NodeId>)> = Vec::new();
    let mut first: HashMap<String, usize> = HashMap::new();
    for slot in slots_in(root) {
        let name = slot.get_attribute("name").unwrap_or("").to_string();
        first.entry(name.clone()).or_insert(slots.len());
        slots.push((slot.id, name, Vec::new()));
    }
    let Some(host) = root.shadow_host() else { return slots };
    if is_manual(root) {
        for (id, _, nodes) in &mut slots {
            *nodes = manually_assigned(root, &host, *id).iter().map(|node| node.id).collect();
        }
    } else {
        for child in host.children() {
            if is_slottable(&child) {
                if let Some(slot) = first.get(slottable_name(&child)).and_then(|at| slots.get_mut(*at)) {
                    slot.2.push(child.id);
                }
            }
        }
    }
    slots
}

impl Document {
    /// The slots of this document owed a `slotchange` since the last call, each once: in tree order per shadow root, then
    /// those that left it.
    pub fn take_slot_changes(&self) -> Vec<Rc<Node>> {
        let (mine, others): (Vec<Touched>, Vec<Touched>) = TOUCHED.with(|list| {
            list.take().into_iter().filter(|t| t.root.strong_count() > 0).partition(|t| {
                t.root.upgrade().is_some_and(|root| self.get_node(root.id).is_some_and(|node| Rc::ptr_eq(&node, &root)))
            })
        });
        TOUCHED.with(|list| list.borrow_mut().extend(others));
        let mut changed = Vec::new();
        for touched in mine {
            let Some(root) = touched.root.upgrade() else { continue };
            let before = SEEN.with(|seen| entry(&seen.borrow(), &root));
            let by_name = !is_manual(&root);
            let held = |id: NodeId| before.iter().find(|(slot, _)| *slot == id).map(|(_, nodes)| nodes.as_slice());
            let now = assignment(&root);
            let mut names_seen: Vec<&str> = Vec::new();
            for (id, name, nodes) in &now {
                let first_of_name = !names_seen.contains(&name.as_str());
                names_seen.push(name);
                let (known, was) = (held(*id).is_some(), held(*id).unwrap_or(&[]));
                let owed = was != nodes.as_slice()
                    || touched.assigned.contains(id)
                    || (by_name && known && first_of_name && touched.names.iter().any(|n| n == name))
                    || (touched.removed.contains(id) && !was.is_empty())
                    || (touched.fallback.contains(id) && was.is_empty() && nodes.is_empty());
                if owed {
                    changed.push(*id);
                }
            }
            for (id, was) in &before {
                if !was.is_empty() && !now.iter().any(|(slot, ..)| slot == id) {
                    changed.push(*id);
                }
            }
            let slots = now.into_iter().map(|(id, _, nodes)| (id, nodes)).collect();
            SEEN.with(|seen| keep(&mut seen.borrow_mut(), &root, slots));
        }
        changed.into_iter().filter_map(|id| self.get_node(id)).collect()
    }
}
