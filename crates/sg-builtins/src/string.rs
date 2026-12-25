//! `String` and its prototype. Not built yet: every standard name of the prototype stops the program.
use crate::{absent, absent_symbols};
use sg_vm::{intrinsic, Halt, Key, Scope, Store};

/// What the prototype has in the language and not here yet, in V8's order. Without these a program that calls
/// `'a'.padStart(2)` would be told there is no such function, or be handed `Object.prototype`'s `toString`.
const ABSENT: &[&str] = &[
    "constructor", "anchor", "at", "big", "blink", "bold", "charAt", "charCodeAt", "codePointAt", "concat", "endsWith",
    "fontcolor", "fontsize", "fixed", "includes", "indexOf", "isWellFormed", "italics", "lastIndexOf", "link", "localeCompare",
    "match", "matchAll", "normalize", "padEnd", "padStart", "repeat", "replace", "replaceAll", "search", "slice", "small",
    "split", "strike", "sub", "substr", "substring", "sup", "startsWith", "toString", "toWellFormed", "trim", "trimStart",
    "trimLeft", "trimEnd", "trimRight", "toLocaleLowerCase", "toLocaleUpperCase", "toLowerCase", "toUpperCase", "valueOf",
];

pub(crate) fn install<S: Store>(cx: &Scope<'_, S>) -> Result<(), Halt> {
    absent(cx, cx.at(intrinsic::STRING_PROTO), ABSENT)?;
    absent_symbols(cx, cx.at(intrinsic::STRING_PROTO), &[Key::ITERATOR])
}
