//! Ordinary objects on the heap: the shape in the header, the values in slots.

use crate::{Attributes, Property, PropertyKey, ProtoId, Root, ShapeId, ShapeTable, SlotIndex};
use sg_heap::{Heap, Local, OutOfMemory, Scope, OBJECT};
use sg_value::Value;
use std::cell::{Ref, RefCell};

/// The heap kind of an object that has a shape.
pub const KIND_OBJECT: u16 = OBJECT;
/// The heap kind of an overflow array: slots and nothing else. Script never sees one.
pub const KIND_STORE: u16 = OBJECT | 1;

/// Why a property was not defined. The object is as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefineError {
    OutOfMemory,
    /// The key is new and the object takes no new keys.
    NotExtensible,
    /// The object has too many keys for a shape.
    NeedsDictionary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deleted {
    Absent,
    Removed,
    /// The key is not the newest one; the object is as it was.
    NeedsDictionary,
}

/// The objects of one heap and their shapes. Using it with an object of another heap panics or gives nonsense;
/// it cannot touch memory, since every access goes through the heap's handles.
#[derive(Default)]
pub struct Objects {
    shapes: RefCell<ShapeTable>,
}

impl Objects {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn shapes(&self) -> Ref<'_, ShapeTable> {
        self.shapes.borrow()
    }

    /// A new object with no properties.
    pub fn create<'s>(&self, scope: &'s Scope<Value>, root: Root) -> Result<Local<'s>, OutOfMemory> {
        let _ = (scope, root);
        todo!()
    }

    /// The object's shape; panics if the handle does not hold an object made by `create`.
    pub fn shape(&self, scope: &Scope<Value>, object: Local) -> ShapeId {
        let _ = (scope, object);
        todo!()
    }

    /// The value in a slot of the object's shape. This is what a cache hit does: no lookup.
    pub fn load<'s>(&self, scope: &'s Scope<Value>, object: Local, slot: SlotIndex) -> Local<'s> {
        let _ = (object, slot);
        scope.immediate(Value::undefined())
    }

    /// Writes a slot of the object's shape. Never allocates.
    pub fn store(&self, scope: &Scope<Value>, object: Local, slot: SlotIndex, value: Local) {
        let _ = (scope, object, slot, value);
    }

    /// An own property's value and attributes.
    pub fn get_own<'s>(
        &self,
        scope: &'s Scope<Value>,
        object: Local,
        key: PropertyKey,
    ) -> Option<(Local<'s>, Attributes)> {
        let _ = (scope, object, key);
        None
    }

    /// Adds an own property, or gives an existing one this value and these attributes. It does not ask whether the
    /// old attributes allow that: the caller does. Allocates only when the overflow array must grow. Panics for
    /// an array index, which is an element.
    pub fn define_own(
        &self,
        scope: &Scope<Value>,
        object: Local,
        key: PropertyKey,
        attributes: Attributes,
        value: Local,
    ) -> Result<Property, DefineError> {
        let _ = (scope, object, key, attributes, value);
        Err(DefineError::OutOfMemory)
    }

    /// Removes an own property and lets go of its value. It does not ask whether the property is configurable.
    pub fn delete_own(&self, scope: &Scope<Value>, object: Local, key: PropertyKey) -> Deleted {
        let _ = (scope, object, key);
        Deleted::Absent
    }

    /// The own keys in the order they were added.
    pub fn own_keys(&self, scope: &Scope<Value>, object: Local) -> Vec<(PropertyKey, Attributes)> {
        let _ = (scope, object);
        Vec::new()
    }

    pub fn set_proto(&self, scope: &Scope<Value>, object: Local, proto: Option<ProtoId>) {
        let _ = (scope, object, proto);
    }

    pub fn prevent_extensions(&self, scope: &Scope<Value>, object: Local) {
        let _ = (scope, object);
    }

    /// How long the object's overflow array is.
    pub fn overflow_len(&self, scope: &Scope<Value>, object: Local) -> u32 {
        let _ = (scope, object);
        0
    }

    /// Frees the shapes no object in the heap has, and returns their ids for caches to forget. An object that is
    /// dead but not yet collected still counts, so call this after `Heap::collect`.
    pub fn sweep_shapes(&self, heap: &Heap<Value>) -> Vec<ShapeId> {
        let _ = heap;
        Vec::new()
    }
}
