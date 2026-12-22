//! Arrays: objects whose `length` is one past their highest element, or more, and cuts them short when it is
//! made less.

use crate::{Objects, PropertyKey, Root};
use sg_heap::{Local, OutOfMemory, Scope};
use sg_value::Value;

/// The class of an array. An object of this class is made by `Objects::create_array` and by nothing else.
pub const CLASS_ARRAY: u8 = 255;

impl Objects {
    /// A new array with no elements. Its length is an own property under `length_key`, the same key for every
    /// array, in the first slot the shape gives out, which has to be in the object.
    pub fn create_array<'s>(
        &self,
        _scope: &'s Scope<Value>,
        _root: Root,
        _length_key: PropertyKey,
        _length: u32,
    ) -> Result<Local<'s>, OutOfMemory> {
        todo!("SG2 slice 8")
    }

    pub fn is_array(&self, _scope: &Scope<Value>, _object: Local) -> bool {
        todo!("SG2 slice 8")
    }

    /// The array's length. Panics for an object that is not an array.
    pub fn array_length(&self, _scope: &Scope<Value>, _array: Local) -> u32 {
        todo!("SG2 slice 8")
    }

    /// `array.length = length`, once the caller has made the value a length.
    pub fn set_array_length(&self, _scope: &Scope<Value>, _array: Local, _length: u32) -> Result<bool, OutOfMemory> {
        todo!("SG2 slice 8")
    }
}
