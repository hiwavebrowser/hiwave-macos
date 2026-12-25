//! `Number` and its prototype. Not built yet: every standard name of the prototype stops the program.
use crate::{absent};
use sg_vm::{intrinsic, Halt, Scope, Store};

/// What the prototype has in the language and not here yet, in V8's order.
const ABSENT: &[&str] = &["constructor", "toExponential", "toFixed", "toPrecision", "toString", "valueOf", "toLocaleString"];

pub(crate) fn install<S: Store>(cx: &Scope<'_, S>) -> Result<(), Halt> {
    absent(cx, cx.at(intrinsic::NUMBER_PROTO), ABSENT)
}
