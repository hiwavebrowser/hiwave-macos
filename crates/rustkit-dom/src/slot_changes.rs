//! Which slots are owed a `slotchange` (DOM §4.2.2.5 "signal a slot change").
//!
//! The standard keeps each slot's assigned nodes and compares them at every change. Here assignment is computed when it is
//! read (`shadow.rs`), so a tree write only notes the shadow root it may concern, and [`Document::take_slot_changes`]
//! compares that root's slots with what they held when it last looked. A write notes nothing until the thread's first shadow
//! root, and one that touches no host, slot or slotted child costs a few checks.

use super::shadow::{is_slottable, slottable_name};
use super::{Document, Node, NodeId, NodeType};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

/// What happened under one shadow root (or to its host's children) since the last look.
#[derive(Default)]
struct Touched {
    root: Weak<Node>,
    /// Slot names a host's child came to or left: that slot is signalled even when it ends with the nodes it had.
    names: HashSet<String>,
    /// Slots taken out of the tree.
    removed: HashSet<NodeId>,
    /// Slots whose own children, the fallback content, changed.
    fallback: HashSet<NodeId>,
    /// Slots whose list `assign()` changed, or that lost a node to another slot's. Chrome 148 signals them also when no
    /// node involved is the host's child.
    assigned: HashSet<NodeId>,
}

/// A shadow root's slots in tree order, with their assigned nodes.
type Slots = Vec<(NodeId, Vec<NodeId>)>;

/// The roots touched, and where each is in the list, by address.
#[derive(Default)]
struct Touches {
    list: Vec<Touched>,
    at: HashMap<usize, usize>,
}

/// Touched roots of other documents kept for them (frames share the thread). Past this the oldest go.
const MAX_FOREIGN_TOUCHES: usize = 1024;

/// What `slot.assign()` gave the slots of one shadow root: each slot's nodes in order, and each node's slot.
#[derive(Default)]
struct Manual {
    slots: HashMap<NodeId, (Weak<Node>, Vec<(NodeId, Weak<Node>)>)>,
    slot_of: HashMap<NodeId, NodeId>,
}

/// Per shadow root, by the root's address, which its `Weak` proves is still that root's.
type ByRoot<T> = HashMap<usize, (Weak<Node>, T)>;

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static TOUCHED: RefCell<Touches> = RefCell::default();
    static SEEN: RefCell<ByRoot<Slots>> = RefCell::default();
    static MANUAL: RefCell<ByRoot<Manual>> = RefCell::default();
}

fn key_of(root: &Rc<Node>) -> usize {
    Rc::as_ptr(root) as usize
}

/// A new entry for `root`; entries of roots that are gone go when the map has doubled.
fn keep<T>(map: &mut ByRoot<T>, root: &Rc<Node>, value: T) {
    if map.len() >= 64 && map.len().is_power_of_two() {
        map.retain(|_, (held, _)| held.strong_count() > 0);
    }
    map.insert(key_of(root), (Rc::downgrade(root), value));
}

fn held<'m, T>(map: &'m ByRoot<T>, root: &Rc<Node>) -> Option<&'m T> {
    map.get(&key_of(root)).filter(|(held, _)| std::ptr::eq(held.as_ptr(), Rc::as_ptr(root))).map(|(_, value)| value)
}

fn take_held<T>(map: &mut ByRoot<T>, root: &Rc<Node>) -> Option<T> {
    let (held, value) = map.remove(&key_of(root))?;
    std::ptr::eq(held.as_ptr(), Rc::as_ptr(root)).then_some(value)
}

/// `slot.assign(nodes)` (HTML §4.12.4): `slot` is the one slot of its tree with these nodes. They show only under
/// `slotAssignment: "manual"`, and only those that are the host's children.
pub fn assign_nodes(slot: &Rc<Node>, nodes: &[Rc<Node>]) {
    let Some(root) = slot.containing_shadow_root() else { return };
    let mut manual = MANUAL.with(|map| take_held(&mut map.borrow_mut(), &root)).unwrap_or_default();
    let mut given: HashSet<NodeId> = HashSet::new();
    let list: Vec<(NodeId, Weak<Node>)> =
        nodes.iter().filter(|node| given.insert(node.id)).map(|node| (node.id, Rc::downgrade(node))).collect();
    let before = manual.slots.remove(&slot.id).map(|(_, nodes)| nodes).unwrap_or_default();
    for (id, _) in &before {
        manual.slot_of.remove(id);
    }
    let losers: HashSet<NodeId> = given.iter().filter_map(|id| manual.slot_of.insert(*id, slot.id)).collect();
    for loser in &losers {
        if let Some((_, nodes)) = manual.slots.get_mut(loser) {
            nodes.retain(|(id, _)| !given.contains(id));
        }
    }
    let changed = !before.iter().map(|(id, _)| id).eq(list.iter().map(|(id, _)| id));
    manual.slots.insert(slot.id, (Rc::downgrade(slot), list));
    MANUAL.with(|map| keep(&mut map.borrow_mut(), &root, manual));
    crate::note_mutation();
    crate::svg_track::note_all();
    touch(&root, |t| {
        if changed {
            t.assigned.insert(slot.id);
        }
        t.assigned.extend(losers);
    });
}

/// The nodes `assign()` gave `slot` that are children of `host` now, in the order given.
pub(crate) fn manually_assigned(root: &Rc<Node>, host: &Rc<Node>, slot: NodeId) -> Vec<Rc<Node>> {
    MANUAL.with(|map| {
        let map = map.borrow();
        let Some((_, nodes)) = held(&map, root).and_then(|manual| manual.slots.get(&slot)) else { return Vec::new() };
        let of_host = |node: &Rc<Node>| node.parent().is_some_and(|parent| Rc::ptr_eq(&parent, host));
        nodes.iter().filter_map(|(_, node)| node.upgrade().filter(of_host)).collect()
    })
}

/// The slot of `root`'s tree that `assign()` gave `node` to.
pub(crate) fn manual_slot_of(root: &Rc<Node>, node: NodeId) -> Option<Rc<Node>> {
    let slot = MANUAL.with(|map| {
        let map = map.borrow();
        let manual = held(&map, root)?;
        manual.slots.get(manual.slot_of.get(&node)?)?.0.upgrade()
    })?;
    slot.containing_shadow_root().is_some_and(|holder| Rc::ptr_eq(&holder, root)).then_some(slot)
}

/// This thread has a shadow root.
pub(crate) fn arm() {
    ARMED.with(|armed| armed.set(true));
}

fn touch(root: &Rc<Node>, how: impl FnOnce(&mut Touched)) {
    TOUCHED.with(|touches| {
        let mut touches = touches.borrow_mut();
        let Touches { list, at } = &mut *touches;
        // The entry's `Weak` keeps the root's address from being used again.
        let at = *at.entry(key_of(root)).or_insert_with(|| {
            list.push(Touched { root: Rc::downgrade(root), ..Touched::default() });
            list.len() - 1
        });
        if let Some(touched) = list.get_mut(at) {
            how(touched);
        }
    });
}

fn add_name(touched: &mut Touched, name: &str) {
    if !touched.names.contains(name) {
        touched.names.insert(name.to_string());
    }
}

/// The slots in `node`'s subtree, itself included. Not in nested shadow trees.
fn slots_in(node: &Rc<Node>) -> Vec<Rc<Node>> {
    let mut found = Vec::new();
    let mut pending = vec![node.clone()];
    while let Some(node) = pending.pop() {
        pending.extend(node.borrow_children().iter().rev().cloned());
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
            touch(&root, |t| {
                t.fallback.insert(parent.id);
            });
        }
    }
}

pub(crate) fn note_inserted(parent: &Rc<Node>, child: &Rc<Node>) {
    if !ARMED.with(Cell::get) {
        return;
    }
    note_child(parent, child);
    // The walk of what came is only for a write inside a shadow tree.
    if let Some(root) = parent.containing_shadow_root() {
        if !slots_in(child).is_empty() {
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
    if let Some(root) = parent.containing_shadow_root() {
        let slots = slots_in(child);
        if !slots.is_empty() {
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
        let all = TOUCHED.with(|touches| {
            let mut touches = touches.borrow_mut();
            touches.at.clear();
            std::mem::take(&mut touches.list)
        });
        let (mine, mut others): (Vec<Touched>, Vec<Touched>) = all.into_iter().filter(|t| t.root.strong_count() > 0).partition(|t| {
            t.root.upgrade().is_some_and(|root| self.get_node(root.id).is_some_and(|node| Rc::ptr_eq(&node, &root)))
        });
        others.drain(..others.len().saturating_sub(MAX_FOREIGN_TOUCHES));
        TOUCHED.with(|touches| {
            let mut touches = touches.borrow_mut();
            touches.at = others.iter().enumerate().map(|(at, t)| (t.root.as_ptr() as usize, at)).collect();
            touches.list = others;
        });
        let mut changed = Vec::new();
        for touched in mine {
            let Some(root) = touched.root.upgrade() else { continue };
            let before = SEEN.with(|seen| take_held(&mut seen.borrow_mut(), &root)).unwrap_or_default();
            let held: HashMap<NodeId, &[NodeId]> = before.iter().map(|(slot, nodes)| (*slot, nodes.as_slice())).collect();
            let by_name = !is_manual(&root);
            let now = assignment(&root);
            let mut names_seen: HashSet<&str> = HashSet::new();
            for (id, name, nodes) in &now {
                let first_of_name = names_seen.insert(name);
                let (known, was) = (held.contains_key(id), held.get(id).copied().unwrap_or(&[]));
                let owed = was != nodes.as_slice()
                    || touched.assigned.contains(id)
                    || (by_name && known && first_of_name && touched.names.contains(name))
                    || (touched.removed.contains(id) && !was.is_empty())
                    || (touched.fallback.contains(id) && was.is_empty() && nodes.is_empty());
                if owed {
                    changed.push(*id);
                }
            }
            let here: HashSet<NodeId> = now.iter().map(|(id, ..)| *id).collect();
            for (id, was) in &before {
                if !was.is_empty() && !here.contains(id) {
                    changed.push(*id);
                }
            }
            let slots = now.into_iter().map(|(id, _, nodes)| (id, nodes)).collect();
            SEEN.with(|seen| keep(&mut seen.borrow_mut(), &root, slots));
        }
        changed.into_iter().filter_map(|id| self.get_node(id)).collect()
    }
}
