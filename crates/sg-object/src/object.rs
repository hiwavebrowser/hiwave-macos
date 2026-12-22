//! Ordinary objects on the heap: the shape in the header, the values in slots.

use crate::{Attributes, Property, PropertyKey, ProtoId, Root, ShapeId, ShapeTable, SlotIndex};
use sg_heap::{Heap, Local, OutOfMemory, Scope, OBJECT};
use sg_value::Value;
use std::cell::{Ref, RefCell};
use std::collections::HashSet;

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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deleted {
    Absent,
    Removed,
}

/// The objects of one heap and their shapes. Using it with an object of another heap panics or gives nonsense;
/// it cannot touch memory, since every access goes through the heap's handles.
#[derive(Default)]
pub struct Objects {
    shapes: RefCell<ShapeTable>,
}

/// Where the heap keeps an object's parts: the overflow array, the elements, then the inline slots.
const OVERFLOW: u32 = 0;
const FIRST_INLINE: u32 = 2;
/// The shape id is the low half of the object's shape word; the high half is kept for the elements kind.
const SHAPE_BITS: u64 = 0xFFFF_FFFF;

impl Objects {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn shapes(&self) -> Ref<'_, ShapeTable> {
        self.shapes.borrow()
    }

    /// A new object with no properties.
    pub fn create<'s>(&self, scope: &'s Scope<Value>, root: Root) -> Result<Local<'s>, OutOfMemory> {
        let shape = self.shapes.borrow_mut().root(root);
        let object = scope.alloc(KIND_OBJECT, FIRST_INLINE + u32::from(root.inline_slots))?;
        scope.set_meta(object, u64::from(shape.to_bits()));
        Ok(object)
    }

    /// The object's shape; panics if the handle does not hold an object made by `create`.
    pub fn shape(&self, scope: &Scope<Value>, object: Local) -> ShapeId {
        assert_eq!(scope.kind(object), KIND_OBJECT, "not an object with a shape");
        ShapeId::from_bits(scope.meta(object) as u32).expect("an object has a shape")
    }

    fn set_shape(&self, scope: &Scope<Value>, object: Local, shape: ShapeId) {
        scope.set_meta(object, scope.meta(object) & !SHAPE_BITS | u64::from(shape.to_bits()));
    }

    /// Calls `f` with the heap object and the slot in it where `slot` of the shape is stored.
    fn with_slot<R>(
        &self,
        scope: &Scope<Value>,
        object: Local,
        slot: SlotIndex,
        f: impl FnOnce(&Scope<Value>, Local, u32) -> R,
    ) -> R {
        match (slot.as_inline(), slot.as_overflow()) {
            (Some(inline), _) => f(scope, object, FIRST_INLINE + u32::from(inline)),
            (None, Some(index)) => {
                let inner = scope.child();
                let array = inner.load(object, OVERFLOW);
                f(&inner, array, index)
            }
            (None, None) => unreachable!("a slot is inline or in the overflow array"),
        }
    }

    /// The value in a slot of the object's shape. This is what a cache hit does: no lookup.
    pub fn load<'s>(&self, scope: &'s Scope<Value>, object: Local, slot: SlotIndex) -> Local<'s> {
        let to = scope.immediate(Value::undefined());
        self.with_slot(scope, object, slot, |scope, holder, index| scope.load_into(to, holder, index));
        to
    }

    /// Writes a slot of the object's shape. Never allocates.
    pub fn store(&self, scope: &Scope<Value>, object: Local, slot: SlotIndex, value: Local) {
        self.with_slot(scope, object, slot, |scope, holder, index| scope.store(holder, index, value));
    }

    /// An own property's value and attributes.
    pub fn get_own<'s>(
        &self,
        scope: &'s Scope<Value>,
        object: Local,
        key: PropertyKey,
    ) -> Option<(Local<'s>, Attributes)> {
        let property = self.shapes.borrow().lookup(self.shape(scope, object), key)?;
        Some((self.load(scope, object, property.slot), property.attributes))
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
        let shape = self.shape(scope, object);
        let mut shapes = self.shapes.borrow_mut();
        let (to, slot) = match shapes.lookup(shape, key) {
            Some(property) => (shapes.reconfigure(shape, key, attributes), property.slot),
            None if !shapes.is_extensible(shape) => return Err(DefineError::NotExtensible),
            None => {
                // Too many keys for a shape: the object gets a dictionary of its own, which has no limit.
                let added = shapes.add(shape, key, attributes).unwrap_or_else(|| {
                    let dictionary = shapes.to_dictionary(shape);
                    shapes.add(dictionary, key, attributes).expect("a dictionary takes any number of keys")
                });
                let capacity = shapes.overflow_capacity(added.to);
                if let Some(index) = added.slot.as_overflow() {
                    if self.reserve(scope, object, index, capacity).is_err() {
                        // The object keeps the shape it had. If that is a dictionary, the key is already in it.
                        if added.to == shape {
                            shapes.remove(shape, key);
                        }
                        return Err(DefineError::OutOfMemory);
                    }
                }
                (added.to, added.slot)
            }
        };
        drop(shapes);
        self.store(scope, object, slot, value);
        self.set_shape(scope, object, to);
        Ok(Property { slot, attributes })
    }

    /// Makes sure the overflow array has slot `index`, replacing it by one of `capacity` slots if it does not.
    /// An array that a deleted key left longer than the shape needs is kept.
    fn reserve(&self, scope: &Scope<Value>, object: Local, index: u32, capacity: u32) -> Result<(), OutOfMemory> {
        let have = self.overflow_len(scope, object);
        if index < have {
            return Ok(());
        }
        let inner = scope.child();
        let (old, value) = (inner.load(object, OVERFLOW), inner.immediate(Value::undefined()));
        let new = inner.alloc(KIND_STORE, capacity)?;
        for i in 0..have {
            inner.load_into(value, old, i);
            inner.store(new, i, value);
        }
        inner.store(object, OVERFLOW, new);
        Ok(())
    }

    /// Removes an own property and lets go of its value. It does not ask whether the property is configurable.
    /// Never allocates on the heap.
    pub fn delete_own(&self, scope: &Scope<Value>, object: Local, key: PropertyKey) -> Deleted {
        let shape = self.shape(scope, object);
        let mut shapes = self.shapes.borrow_mut();
        let Some(property) = shapes.lookup(shape, key) else { return Deleted::Absent };
        // Only the newest key comes off a shape. For any other the object gets a dictionary of its own.
        let to = shapes.remove(shape, key).unwrap_or_else(|| {
            let dictionary = shapes.to_dictionary(shape);
            shapes.remove(dictionary, key).expect("a dictionary gives up any key")
        });
        self.with_slot(scope, object, property.slot, |scope, holder, index| {
            scope.store_immediate(holder, index, Value::undefined())
        });
        self.set_shape(scope, object, to);
        Deleted::Removed
    }

    /// The own keys in the order they were added.
    pub fn own_keys(&self, scope: &Scope<Value>, object: Local) -> Vec<(PropertyKey, Attributes)> {
        let shapes = self.shapes.borrow();
        shapes.properties(self.shape(scope, object)).map(|(key, property)| (key, property.attributes)).collect()
    }

    pub fn set_proto(&self, scope: &Scope<Value>, object: Local, proto: Option<ProtoId>) {
        let to = self.shapes.borrow_mut().set_proto(self.shape(scope, object), proto);
        self.set_shape(scope, object, to);
    }

    pub fn prevent_extensions(&self, scope: &Scope<Value>, object: Local) {
        let to = self.shapes.borrow_mut().prevent_extensions(self.shape(scope, object));
        self.set_shape(scope, object, to);
    }

    /// How long the object's overflow array is.
    pub fn overflow_len(&self, scope: &Scope<Value>, object: Local) -> u32 {
        let inner = scope.child();
        let array = inner.load(object, OVERFLOW);
        if inner.get(array).is_heap_pointer() {
            inner.slots(array)
        } else {
            0
        }
    }

    /// Frees the shapes no object in the heap has, and returns their ids for caches to forget. An object that is
    /// dead but not yet collected still counts, so call this after `Heap::collect`.
    pub fn sweep_shapes(&self, heap: &Heap<Value>) -> Vec<ShapeId> {
        let mut live = HashSet::new();
        heap.for_each_meta(|kind, meta| {
            if kind == KIND_OBJECT {
                live.extend(ShapeId::from_bits(meta as u32));
            }
        });
        self.shapes.borrow_mut().sweep(|shape| live.contains(&shape))
    }
}
