//! The functions of the global object: `parseInt`, `parseFloat`, `isNaN`, `isFinite` and the URI functions. Not built yet: the globals stay names that stops the program when it is read.
use sg_vm::{Halt, Scope, Store};

pub(crate) fn install<S: Store>(_cx: &Scope<'_, S>) -> Result<(), Halt> {
    Ok(())
}
