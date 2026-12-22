//! What a realm needs beside ordinary objects: the global object with a cell per name, and a shape for each kind
//! of primitive so that a method call on a string or a number caches like any other.

use crate::{Lookup, Objects, PropertyKey, ShapeId, SlotIndex};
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
}

impl Objects {
    /// Makes `object` the realm's global object, once. It becomes a dictionary and lives as long as the realm.
    pub fn set_global_object(&self, scope: &Scope<Value>, object: Local) {
        let _ = (scope, object);
        todo!("SG2 slice 7")
    }

    pub fn global_object<'s>(&self, scope: &'s Scope<Value>) -> Local<'s> {
        let _ = scope;
        todo!("SG2 slice 7")
    }

    /// The cell for a name on the global object, whether or not the name is there yet. The same name always
    /// gives the same cell.
    pub fn global_cell(&self, name: PropertyKey) -> GlobalCell {
        let _ = name;
        todo!("SG2 slice 7")
    }

    /// One load: what a read or a write of the global has to check.
    pub fn global_state(&self, cell: GlobalCell) -> GlobalState {
        let _ = cell;
        todo!("SG2 slice 7")
    }

    /// The value in the cell's slot, or the pair if it is an accessor; `None` if the name is missing.
    pub fn load_global<'s>(&self, scope: &'s Scope<Value>, cell: GlobalCell) -> Option<Local<'s>> {
        let _ = (scope, cell);
        todo!("SG2 slice 7")
    }

    /// Writes the cell's slot if the cell is `Mutable`; `false`, and nothing is written, if it is anything else.
    pub fn store_global(&self, scope: &Scope<Value>, cell: GlobalCell, value: Local) -> bool {
        let _ = (scope, cell, value);
        todo!("SG2 slice 7")
    }

    /// The shape that stands for every primitive whose methods are on `proto`: a cache keeps it as it keeps an
    /// object's. It has no properties, and it and the prototype live as long as the realm.
    pub fn primitive_shape(&self, scope: &Scope<Value>, proto: Local, class: u8) -> ShapeId {
        let _ = (scope, proto, class);
        todo!("SG2 slice 7")
    }

    /// `lookup_get` for a receiver that is not an object: where `key` is read from above `shape`.
    pub fn lookup_get_from(&self, shape: ShapeId, key: PropertyKey) -> Lookup {
        let _ = (shape, key);
        todo!("SG2 slice 7")
    }
}
