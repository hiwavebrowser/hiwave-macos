//! Arrays: objects whose `length` is one past their highest element, or more, and cuts them short when it is
//! made less.
//!
//! The length is an ordinary own property in the shape, so a read of it is cached like any read. It is the first
//! property the array gets and is never deleted, so it is always in the first slot the shape gives out. What is
//! not ordinary is a store to it, which `lookup_set` therefore never lets a cache keep.

use crate::{Attributes, Descriptor, ElementsKind, Objects, PropertyKey, Root};
use sg_heap::{Local, OutOfMemory, Scope};
use sg_value::Value;

/// The class of an array. An object of this class is made by `Objects::create_array` and by nothing else.
pub const CLASS_ARRAY: u8 = 255;

/// A length as an array stores it: an int32 when it fits.
fn length_value(length: u32) -> Value {
    match i32::try_from(length) {
        Ok(small) => Value::int32(small),
        Err(_) => Value::from_f64(f64::from(length)),
    }
}

/// The length a value is, if it is a whole number from 0 to 2^32 - 1.
pub(crate) fn as_length(value: Value) -> Option<u32> {
    if let Some(small) = value.as_int32() {
        return u32::try_from(small).ok();
    }
    let number = value.as_f64()?;
    ((0.0..=f64::from(u32::MAX)).contains(&number) && number.fract() == 0.0).then_some(number as u32)
}

impl Objects {
    /// A new array with no elements. Its length is an own property under `length_key`, the same key for every
    /// array, in the first slot the shape gives out, which has to be in the object. The property is writable
    /// and neither enumerable nor configurable.
    pub fn create_array<'s>(
        &self,
        scope: &'s Scope<Value>,
        root: Root,
        length_key: PropertyKey,
        length: u32,
    ) -> Result<Local<'s>, OutOfMemory> {
        assert_eq!(root.class, CLASS_ARRAY, "an array's root has CLASS_ARRAY");
        assert!(root.inline_slots > root.reserved, "an array keeps its length in the object");
        let key = *self.realm.borrow_mut().length_key.get_or_insert(length_key);
        assert!(key == length_key, "one key is the length of every array");
        let array = self.create_with(scope, root)?;
        let inner = scope.child();
        let length = inner.immediate(length_value(length));
        let defined = self.define_own(&inner, array, key, Attributes::WRITABLE, length);
        defined.expect("the first slot is in the object, so nothing is allocated");
        Ok(array)
    }

    pub fn is_array(&self, scope: &Scope<Value>, object: Local) -> bool {
        self.shapes().class(self.shape(scope, object)) == CLASS_ARRAY
    }

    /// Whether `key` is this object's length that follows its elements.
    pub(crate) fn is_array_length(&self, scope: &Scope<Value>, object: Local, key: PropertyKey) -> bool {
        self.realm.borrow().length_key == Some(key) && self.is_array(scope, object)
    }

    /// The array's length. Panics for an object that is not an array.
    pub fn array_length(&self, scope: &Scope<Value>, array: Local) -> u32 {
        assert!(self.is_array(scope, array), "not an array");
        let slot = self.shapes().first_slot(self.shape(scope, array));
        let inner = scope.child();
        as_length(inner.get(self.load(&inner, array, slot))).expect("an array's length is a length")
    }

    fn write_length(&self, scope: &Scope<Value>, array: Local, length: u32) {
        let slot = self.shapes().first_slot(self.shape(scope, array));
        let inner = scope.child();
        self.store(&inner, array, slot, inner.immediate(length_value(length)));
    }

    fn length_is_writable(&self, scope: &Scope<Value>, array: Local) -> bool {
        let key = self.realm.borrow().length_key.expect("an array was made");
        let length = self.shapes().lookup(self.shape(scope, array), key).expect("an array has its length");
        length.attributes.contains(Attributes::WRITABLE)
    }

    /// An element was added at `index`: if the object is an array, its length is past it from now on.
    pub(crate) fn raise_length(&self, scope: &Scope<Value>, object: Local, index: u32) {
        if self.is_array(scope, object) && index >= self.array_length(scope, object) {
            self.write_length(scope, object, index + 1);
        }
    }

    /// Whether a new element may go in at `index`: not at or past an array's length that cannot change.
    pub(crate) fn length_admits(&self, scope: &Scope<Value>, object: Local, index: u32) -> bool {
        !self.is_array(scope, object)
            || index < self.array_length(scope, object)
            || self.length_is_writable(scope, object)
    }

    /// `array.length = length`, once the caller has made the value a length. `false` if the length cannot
    /// change, or if an element that cannot be deleted stopped the cut: the length is then just past it.
    pub fn set_array_length(&self, scope: &Scope<Value>, array: Local, length: u32) -> Result<bool, OutOfMemory> {
        assert!(self.is_array(scope, array), "not an array");
        if !self.length_is_writable(scope, array) {
            return Ok(false);
        }
        let key = self.realm.borrow().length_key.expect("an array was made");
        let inner = scope.child();
        let value = Descriptor { value: Some(inner.immediate(length_value(length))), ..Descriptor::default() };
        self.define_length(&inner, array, key, value)
    }

    /// `Object.defineProperty(array, "length", descriptor)`: the specification's ArraySetLength, after the
    /// conversion of the value.
    pub(crate) fn define_length(
        &self,
        scope: &Scope<Value>,
        array: Local,
        key: PropertyKey,
        descriptor: Descriptor,
    ) -> Result<bool, OutOfMemory> {
        let never = |_: Local, _: Local| false;
        let inner = scope.child();
        if descriptor.writable == Some(false) && self.elements_kind(&inner, array) != ElementsKind::Dictionary {
            // With a length that cannot change, a store has to ask it first. Only the long way does, and
            // elements that are a dictionary always go the long way. Done first, while nothing can be half done.
            self.elements_to_dictionary(&inner, array)?;
        }
        let Some(value) = descriptor.value else {
            return self.define_ordinary(&inner, array, key, descriptor, never);
        };
        let new = as_length(inner.get(value)).expect("the caller converts a value to a length before defining it");
        // The ordinary steps refuse another value for a length that cannot change, and whatever else a length
        // cannot be. The specification keeps the length writable until the elements are cut; here the cut
        // writes the length itself, so the order makes no difference.
        let stored = Descriptor { value: Some(inner.immediate(length_value(new))), ..descriptor };
        if !self.define_ordinary(&inner, array, key, stored, never)? {
            return Ok(false);
        }
        // Nothing is cut when the length did not get less: no element was at or past the old one.
        let reached = self.cut_elements(&inner, array, new);
        if reached != new {
            self.write_length(&inner, array, reached);
        }
        Ok(reached == new)
    }
}
