//! Sealing and freezing: an object that takes no new keys and whose properties are fixed, and for a frozen one
//! also read-only.

use crate::{Attributes, ElementsKind, Objects};
use sg_heap::{Local, OutOfMemory, Scope};
use sg_value::Value;

/// How far an object is closed, beyond taking no new keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Integrity {
    /// No property can be deleted or reconfigured.
    Sealed,
    /// Sealed, and no value can be written. A setter still runs.
    Frozen,
}

impl Objects {
    /// `Object.seal` or `Object.freeze` on an ordinary object or an array. It always succeeds, unless there is
    /// no memory, and then nothing has changed. Objects of one shape get one shape, in one step however many
    /// keys they have; the elements become a dictionary, which is where an element's attributes are kept.
    pub fn set_integrity(&self, scope: &Scope<Value>, object: Local, level: Integrity) -> Result<(), OutOfMemory> {
        let frozen = level == Integrity::Frozen;
        let inner = scope.child();
        // The one step that can fail goes first. An array whose length cannot change has a dictionary even with
        // no elements, as `define_length` leaves it.
        let wanted = self.elements_len(&inner, object) > 0 || (frozen && self.is_array(&inner, object));
        if wanted && self.elements_kind(&inner, object) != ElementsKind::Dictionary {
            self.elements_to_dictionary(&inner, object)?;
        }
        let shape = self.shape(&inner, object);
        let mut shapes = self.shapes.borrow_mut();
        // A store through a prototype was cached on the word that no value above is read-only. Nothing a lookup
        // can find depends on whether a property is configurable, or on whether a prototype takes keys.
        let writable = |attributes: Attributes| attributes.restricted(true) != attributes.restricted(false);
        let is_prototype = shapes.prototype_record(shape).is_some();
        let changed = frozen && is_prototype && !shapes.all_attributes(shape, |attributes| !writable(attributes));
        let to = shapes.set_integrity(shape, frozen);
        self.touched(&shapes, to, changed);
        self.globals_changed(&shapes, to);
        drop(shapes);
        self.set_shape(&inner, object, to);
        self.restrict_elements(&inner, object, frozen);
        Ok(())
    }

    /// `Object.isSealed` or `Object.isFrozen`: whether the object takes no keys and every property and element
    /// is as `set_integrity` would leave it, however it came to be so.
    pub fn test_integrity(&self, scope: &Scope<Value>, object: Local, level: Integrity) -> bool {
        let frozen = level == Integrity::Frozen;
        self.shapes().has_integrity(self.shape(scope, object), frozen)
            && self.all_elements(scope, object, |attributes| attributes.restricted(frozen) == attributes)
    }
}
