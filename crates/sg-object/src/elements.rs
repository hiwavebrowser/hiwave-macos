//! Elements: the properties whose key is an array index. They are stored by number, apart from the shape.

use crate::{Attributes, DefineError, Deleted, Found, Objects};
use sg_heap::{Local, OutOfMemory, Scope};
use sg_value::Value;

/// A store this far past the end of the elements array makes the elements a dictionary instead of growing it.
pub const MAX_GAP: u32 = 1024;

/// What an object's elements are known to hold. It is in the object's header beside the shape id, and it only
/// ever moves down this list. Whatever the kind, an element is stored as a `Value`.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ElementsKind {
    /// Every index below the length holds an int32.
    PackedInt = 0,
    HoleyInt = 1,
    /// Every index below the length holds a number: an int32 or a double.
    PackedDouble = 2,
    HoleyDouble = 3,
    /// Every index below the length holds a value.
    Packed = 4,
    Holey = 5,
    /// Indices in order with their attributes, for elements that are far apart or not plain data.
    Dictionary = 6,
}

impl ElementsKind {
    pub const fn from_bits(bits: u8) -> Option<Self> {
        let _ = bits;
        None
    }

    /// Whether an index below the length can be missing.
    pub const fn is_holey(self) -> bool {
        false
    }
}

impl Objects {
    pub fn elements_kind(&self, scope: &Scope<Value>, object: Local) -> ElementsKind {
        let _ = (scope, object);
        todo!("SG2 slice 5")
    }

    /// One more than the highest index the object can have an element at.
    pub fn elements_len(&self, scope: &Scope<Value>, object: Local) -> u32 {
        let _ = (scope, object);
        todo!("SG2 slice 5")
    }

    /// How many elements fit before the next store allocates.
    pub fn elements_capacity(&self, scope: &Scope<Value>, object: Local) -> u32 {
        let _ = (scope, object);
        todo!("SG2 slice 5")
    }

    /// Makes room for `capacity` elements at once, for a literal or a known length.
    pub fn reserve_elements(&self, scope: &Scope<Value>, object: Local, capacity: u32) -> Result<(), OutOfMemory> {
        let _ = (scope, object, capacity);
        todo!("SG2 slice 5")
    }

    /// The object's own element. A hole, or an index past the end, is `Absent`: the caller goes up the prototypes.
    pub fn get_index<'s>(&self, scope: &'s Scope<Value>, object: Local, index: u32) -> Found<'s> {
        let _ = (scope, object, index);
        todo!("SG2 slice 5")
    }

    pub fn get_own_index<'s>(
        &self,
        scope: &'s Scope<Value>,
        object: Local,
        index: u32,
    ) -> Option<(Local<'s>, Attributes)> {
        let _ = (scope, object, index);
        todo!("SG2 slice 5")
    }

    /// The store of `object[index] = value` when nothing is in its way. `false`, and nothing has changed, when
    /// the elements are a dictionary or the store would make them one, or the index is new and the object takes
    /// no new keys: the caller then does it the long way, with `get_own_index` and `define_index`. It does not
    /// look at the prototypes.
    pub fn set_index(
        &self,
        scope: &Scope<Value>,
        object: Local,
        index: u32,
        value: Local,
    ) -> Result<bool, OutOfMemory> {
        let _ = (scope, object, index, value);
        todo!("SG2 slice 5")
    }

    /// Adds an own element, or gives an existing one this value and these attributes; as `define_own`, it does not
    /// ask whether the old attributes allow that. Panics for 2^32 - 1, which is not an array index.
    pub fn define_index(
        &self,
        scope: &Scope<Value>,
        object: Local,
        index: u32,
        attributes: Attributes,
        value: Local,
    ) -> Result<(), DefineError> {
        let _ = (scope, object, index, attributes, value);
        todo!("SG2 slice 5")
    }

    /// Removes an own element and lets go of its value. Never allocates.
    pub fn delete_index(&self, scope: &Scope<Value>, object: Local, index: u32) -> Deleted {
        let _ = (scope, object, index);
        todo!("SG2 slice 5")
    }

    /// The indices that have an element, lowest first. In the order of an object's own keys they come before
    /// `own_keys`.
    pub fn own_indices(&self, scope: &Scope<Value>, object: Local) -> Vec<(u32, Attributes)> {
        let _ = (scope, object);
        todo!("SG2 slice 5")
    }
}
