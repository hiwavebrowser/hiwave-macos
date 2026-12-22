//! What a realm needs beside ordinary objects: the global object with a cell per name, and a shape for each kind
//! of primitive so that a method call on a string or a number caches like any other.

use crate::{Attributes, Lookup, Objects, Property, PropertyKey, Root, ShapeId, ShapeTable, SlotIndex};
use sg_heap::{Global, Local, Scope, OBJECT};
use sg_value::Value;
use std::collections::HashMap;

/// Heap kinds from here up are the embedder's, for things that have no shape: an environment, the saved
/// registers of a generator. This crate never looks inside one. The kinds below this are its own.
pub const KIND_FIRST_FREE: u16 = OBJECT | 16;

/// A name on the global object, for as long as the realm lives. Not reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlobalCell(pub(crate) u32);

/// What the global object has under a cell's name right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalState {
    Missing,
    /// A writable data property, in this slot of the global object.
    Mutable(SlotIndex),
    /// A read-only data property.
    Constant(SlotIndex),
    /// A getter and setter pair is in the slot.
    Accessor(SlotIndex),
}

/// The realm's own state, kept by `Objects`.
#[derive(Default)]
pub(crate) struct Realm {
    /// The global object and its shape, which is a dictionary and so never changes.
    pub(crate) global: Option<(ShapeId, Global<Value>)>,
    pub(crate) cells: Vec<GlobalState>,
    pub(crate) names: HashMap<PropertyKey, GlobalCell>,
    /// Shapes that no object has and that are kept, each with the prototype it names.
    pub(crate) pinned: Vec<(ShapeId, Global<Value>)>,
    /// The key every array has its length under, from the first array that was made.
    pub(crate) length_key: Option<PropertyKey>,
}

fn state_of(property: Option<Property>) -> GlobalState {
    match property {
        None => GlobalState::Missing,
        Some(property) if property.attributes.contains(Attributes::ACCESSOR) => GlobalState::Accessor(property.slot),
        Some(property) if property.attributes.contains(Attributes::WRITABLE) => GlobalState::Mutable(property.slot),
        Some(property) => GlobalState::Constant(property.slot),
    }
}

impl Objects {
    /// Makes `object` the realm's global object, once. It becomes a dictionary and lives as long as the realm.
    pub fn set_global_object(&self, scope: &Scope<Value>, object: Local) {
        let shape = self.shape(scope, object);
        let mut realm = self.realm.borrow_mut();
        assert!(realm.global.is_none(), "a realm has one global object");
        // A dictionary's id is its own and never changes, so it is how a change to the global is recognised.
        let dictionary = self.shapes.borrow_mut().to_dictionary(shape);
        self.set_shape(scope, object, dictionary);
        realm.global = Some((dictionary, scope.global(object)));
    }

    pub fn global_object<'s>(&self, scope: &'s Scope<Value>) -> Local<'s> {
        let realm = self.realm.borrow();
        scope.local(&realm.global.as_ref().expect("the realm has no global object yet").1)
    }

    /// The cell for a name on the global object, whether or not the name is there yet. The same name always
    /// gives the same cell.
    pub fn global_cell(&self, name: PropertyKey) -> GlobalCell {
        let mut realm = self.realm.borrow_mut();
        let shape = realm.global.as_ref().expect("the realm has no global object yet").0;
        if let Some(&cell) = realm.names.get(&name) {
            return cell;
        }
        let cell = GlobalCell(u32::try_from(realm.cells.len()).expect("fewer than 2^32 global names"));
        realm.cells.push(state_of(self.shapes.borrow().lookup(shape, name)));
        realm.names.insert(name, cell);
        cell
    }

    /// The global object's shape got, lost or changed `key`: the name's cell, if it has one, follows.
    pub(crate) fn global_changed(&self, shapes: &ShapeTable, shape: ShapeId, key: PropertyKey) {
        let mut realm = self.realm.borrow_mut();
        if realm.global.as_ref().is_some_and(|(global, _)| *global == shape) {
            if let Some(&cell) = realm.names.get(&key) {
                realm.cells[cell.0 as usize] = state_of(shapes.lookup(shape, key));
            }
        }
    }

    /// The global object's shape changed all its keys at once: every cell follows.
    pub(crate) fn globals_changed(&self, shapes: &ShapeTable, shape: ShapeId) {
        let mut realm = self.realm.borrow_mut();
        if realm.global.as_ref().is_some_and(|(global, _)| *global == shape) {
            let Realm { names, cells, .. } = &mut *realm;
            for (&name, &cell) in names.iter() {
                cells[cell.0 as usize] = state_of(shapes.lookup(shape, name));
            }
        }
    }

    /// One load: what a read or a write of the global has to check.
    pub fn global_state(&self, cell: GlobalCell) -> GlobalState {
        self.realm.borrow().cells[cell.0 as usize]
    }

    /// The value in the cell's slot, or the pair if it is an accessor; `None` if the name is missing.
    pub fn load_global<'s>(&self, scope: &'s Scope<Value>, cell: GlobalCell) -> Option<Local<'s>> {
        let (GlobalState::Mutable(slot) | GlobalState::Constant(slot) | GlobalState::Accessor(slot)) =
            self.global_state(cell)
        else {
            return None;
        };
        let to = scope.immediate(Value::undefined());
        let inner = scope.child();
        scope.assign(to, self.load(&inner, self.global_object(&inner), slot));
        Some(to)
    }

    /// Writes the cell's slot if the cell is `Mutable`; `false`, and nothing is written, if it is anything else.
    pub fn store_global(&self, scope: &Scope<Value>, cell: GlobalCell, value: Local) -> bool {
        let GlobalState::Mutable(slot) = self.global_state(cell) else { return false };
        let inner = scope.child();
        self.store(&inner, self.global_object(&inner), slot, value);
        true
    }

    /// The shape that stands for every primitive whose methods are on `proto`: a cache keeps it as it keeps an
    /// object's. It has no properties, and it and the prototype live as long as the realm.
    pub fn primitive_shape(&self, scope: &Scope<Value>, proto: Local, class: u8) -> ShapeId {
        let proto_id = self.as_prototype(scope, proto);
        let root = Root { proto: Some(proto_id), class, inline_slots: 0, reserved: 0 };
        let shape = self.shapes.borrow_mut().root(root);
        let mut realm = self.realm.borrow_mut();
        if !realm.pinned.iter().any(|(pinned, _)| *pinned == shape) {
            realm.pinned.push((shape, scope.global(proto)));
        }
        shape
    }

    /// `lookup_get` for a receiver that is not an object: where `key` is read from above `shape`.
    pub fn lookup_get_from(&self, shape: ShapeId, key: PropertyKey) -> Lookup {
        let (shapes, mut prototypes) = (self.shapes.borrow(), self.prototypes.borrow_mut());
        match shapes.proto(shape) {
            _ if key.as_index().is_some() => Lookup::Uncacheable,
            None => Lookup::Absent { cell: None },
            Some(first) => Self::lookup_above(&shapes, &mut prototypes, first, key),
        }
    }
}
