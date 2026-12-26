//! Writes of elements that need no property looked up.
use crate::interp::{intrinsic, Failure, Halt, Vm};
use crate::store::{Store, Word};
use std::cell::Cell;

impl<S: Store> Vm<S> {
    /// `object[key] = value` in a program, where most keys are small numbers.
    #[inline]
    pub(crate) fn write_element(
        &self,
        object: &Cell<S::V>,
        key: &Cell<S::V>,
        value: &Cell<S::V>,
        strict: bool,
    ) -> Result<(), Halt> {
        let index = key.get().as_int32().and_then(|i| u32::try_from(i).ok());
        if let Some(index) = index.filter(|_| object.get().is_object()) {
            if self.put_element(object, index, value)? {
                return Ok(());
            }
        }
        self.set_element(object, key, value, strict)
    }

    /// `object[index] = value` as one step of the store, with no property looked up. `false`: nothing has changed, and
    /// the general way decides. The key and the value are ready before this is asked, and its answer holds for this one
    /// write: whatever runs next may have changed the array or what it inherits from.
    #[inline]
    pub(crate) fn put_element(&self, object: &Cell<S::V>, index: u32, value: &Cell<S::V>) -> Result<bool, Halt> {
        // What every array inherits from. An index there changes what a write to any other array means, so it goes the
        // general way, whatever the store would say.
        let shared = [intrinsic::ARRAY_PROTO, intrinsic::OBJECT_PROTO];
        let registers = self.store.registers();
        if shared.iter().any(|&proto| registers[proto].get().bits() == object.get().bits()) {
            return Ok(false);
        }
        self.store.put_element(object, index, value).map_err(Failure::halt)
    }
}
