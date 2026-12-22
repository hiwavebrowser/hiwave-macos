//! Sealing and freezing: an object that takes no new keys and whose properties are fixed, and for a frozen one
//! also read-only.

use crate::Objects;
use sg_heap::{Local, OutOfMemory, Scope};
use sg_value::Value;

/// How far an object is closed, beyond taking no new keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Integrity {
    /// No property can be deleted or reconfigured.
    Sealed,
    /// Sealed, and no data property can be written.
    Frozen,
}

impl Objects {
    /// `Object.seal` or `Object.freeze`.
    pub fn set_integrity(&self, _scope: &Scope<Value>, _object: Local, _level: Integrity) -> Result<(), OutOfMemory> {
        todo!("SG2 slice 9")
    }

    /// `Object.isSealed` or `Object.isFrozen`.
    pub fn test_integrity(&self, _scope: &Scope<Value>, _object: Local, _level: Integrity) -> bool {
        todo!("SG2 slice 9")
    }
}
