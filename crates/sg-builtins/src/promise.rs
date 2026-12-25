//! `Promise`. Not built yet: the global stays a name that stops the program when it is read.
use sg_vm::{Halt, Scope, Store};

pub(crate) fn install<S: Store>(_cx: &Scope<'_, S>) -> Result<(), Halt> {
    Ok(())
}
