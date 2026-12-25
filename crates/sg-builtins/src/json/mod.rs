//! `JSON`.
//!
//! Neither direction recurses: a text or a value nested a million deep takes memory, not stack. What is open at a
//! moment is kept in an array on the heap, so the registers in use do not grow with the depth either.
//!
//! `parse.rs` has one way through and some shortcuts on it (`read`'s `FAST`). `stringify.rs` first tries the pass in
//! `plain.rs`, which only reads, and starts again with its general way when that meets anything a program could
//! notice. `tests.rs` holds the short ways against the long ones.
use crate::{absent, built, element, global, members, Out};
use sg_vm::{intrinsic, names, Attrs, ErrorKind, Halt, Key, Local, Scope, Store};
use std::rc::Rc;

mod parse;
mod plain;
mod stringify;
#[cfg(test)]
mod tests;

use parse::{parse, raw_json};
use stringify::{is_raw_json, stringify};

/// How deep a reviver is taken, and how deep `stringify` goes into a value that is not plain data. Chrome's limits are
/// of this size and depend on its stack; past them the answer is a `RangeError` there as here.
const REVIVE_DEPTH: usize = 3000;
const STRINGIFY_DEPTH: usize = 5000;
/// The longest string there can be in V8.
const MAX_LENGTH: usize = (1 << 29) - 24;
/// Code units passed over between two looks at the budget, and how many of them take one unit of it.
const CHUNK: usize = 4096;
const UNITS_PER_CHARGE: usize = 16;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let json = cx.object()?;
    let functions =
        [built("parse", 2, parse::<S>), built("stringify", 3, stringify::<S>), built("rawJSON", 1, raw_json::<S>), built("isRawJSON", 1, is_raw_json::<S>)];
    members(&cx, json, &functions)?;
    cx.define(json, Key::TO_STRING_TAG, cx.string("JSON")?, Attrs::CONFIGURABLE)?;
    global(&cx, "JSON", json)
}

/// The property that has the text of `JSON.rawJSON`'s object.
const RAW_JSON: &str = "rawJSON";

/// A register to be assigned to. What it holds first does not matter.
fn register<'s, S: Store>(cx: &'s Scope<'_, S>) -> Out<'s> {
    cx.proto(cx.at(intrinsic::OBJECT_PROTO))
}

fn push(out: &mut Vec<u16>, text: &str) {
    out.extend(text.encode_utf16());
}

/// Throws a new error of `kind`. The message is code units, since it can quote half of a surrogate pair. Without one,
/// a program that reads it stops.
#[cold]
fn throw<S: Store>(outer: &Scope<'_, S>, kind: ErrorKind, message: Option<&[u16]>) -> Halt {
    let cx = outer.child();
    let made = || -> Result<Halt, Halt> {
        let at = ErrorKind::ALL.iter().position(|k| *k == kind).unwrap_or(0);
        let error = cx.error_object(cx.at(intrinsic::ERROR_PROTO + at))?;
        match message {
            Some(message) => cx.define(error, names::MESSAGE, cx.string_units(message)?, Attrs::HIDDEN)?,
            None => absent(&cx, error, &["message"])?,
        }
        Ok(cx.throw(error))
    };
    made().unwrap_or_else(|halt| halt)
}

fn too_deep<S: Store>(cx: &Scope<'_, S>) -> Halt {
    cx.range_error("Maximum call stack size exceeded")
}

/// An object or an array under way, by the keys it had when it was come to.
struct Level {
    /// Its own key in what holds it.
    key: Key,
    keys: Keys,
    at: u64,
}

enum Keys {
    /// The indices below this.
    Below(u64),
    These(Rc<[Key]>),
}

impl Level {
    fn next<S: Store>(&mut self, cx: &Scope<'_, S>) -> Result<Option<Key>, Halt> {
        let key = match &self.keys {
            Keys::Below(length) if self.at < *length => Some(element(cx, self.at)?),
            Keys::Below(_) => None,
            Keys::These(keys) => keys.get(self.at as usize).copied(),
        };
        self.at += 1;
        Ok(key)
    }
}

/// `EnumerableOwnProperties(object, key)`.
fn enumerable<S: Store>(cx: &Scope<'_, S>, object: Local) -> Result<Rc<[Key]>, Halt> {
    let mut names = Vec::new();
    for key in cx.own_keys(object)? {
        cx.charge(1)?;
        let each = cx.child();
        if !matches!(key, Key::Symbol(_)) && matches!(each.own(object, key)?, Some((attrs, ..)) if attrs.enumerable()) {
            names.push(key);
        }
    }
    Ok(names.into())
}
