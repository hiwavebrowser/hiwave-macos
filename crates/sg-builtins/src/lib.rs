//! sg-builtins: the language's built-in objects, written against `sg-vm`'s interface for native code.
//!
//! [`install`] adds them to a new realm. A function here takes its arguments as rooted [`Local`]s and roots whatever
//! it makes in the [`Scope`] it is handed. Where the specification needs something the engine does not have yet
//! (symbols, iterators), the function stops the program as unsupported instead of answering without it.
#![forbid(unsafe_code)]

mod array;
mod boolean;
mod error;
mod function;
mod iterator;
mod math;
mod object;
mod symbol;

use sg_vm::{intrinsic, names, Args, Attrs, Halt, Key, Local, NativeFn, Scope, Store, Vm};

/// What a native function returns.
type Out<'s> = Result<Local<'s>, Halt>;

/// The realm's registers this library keeps objects in.
mod kept {
    use sg_vm::intrinsic::LIBRARY;
    pub const OBJECT: usize = LIBRARY;
    pub const FUNCTION: usize = LIBRARY + 1;
    pub const ARRAY: usize = LIBRARY + 2;
    /// `Error`, then the others in `ErrorKind::ALL`'s order.
    pub const ERROR: usize = LIBRARY + 3;
    /// `Object.prototype.toString` as the realm made it, whatever the property holds later.
    pub const OBJECT_TO_STRING: usize = LIBRARY + 10;
    /// The getter of every property that stands for a built-in that is not there yet.
    pub const ABSENT: usize = LIBRARY + 11;
    /// `Symbol.for`'s symbols, by key.
    pub const SYMBOL_REGISTRY: usize = LIBRARY + 12;
    /// `%IteratorPrototype%`, and the prototypes of the iterators of arrays and of strings.
    pub const ITERATOR_PROTO: usize = LIBRARY + 13;
    pub const ARRAY_ITERATOR_PROTO: usize = LIBRARY + 14;
    pub const STRING_ITERATOR_PROTO: usize = LIBRARY + 15;
}

/// Every global of the library, in the order the fork's global object has them (`Intl` where a build with it puts
/// it). Each starts as a name that is not built yet: reading one stops the program as unsupported, since a program
/// that asks whether `Map` exists must not be told that it does not. What is built then takes its place in the
/// order. After these comes `print`.
const GLOBALS: &[&str] = &[
    "Function", "Object", "Math", "JSON", "Array", "Proxy", "ArrayBuffer", "SharedArrayBuffer", "BigInt", "Boolean", "Date",
    "DataView", "Map", "isFinite", "isNaN", "parseInt", "parseFloat", "Number", "eval", "Set", "String", "RegExp",
    "TypedArray", "Int8Array", "Uint8Array", "Uint8ClampedArray", "Int16Array", "Uint16Array", "Int32Array", "Uint32Array",
    "BigInt64Array", "BigUint64Array", "Float16Array", "Float32Array", "Float64Array", "Symbol", "Error", "RangeError",
    "ReferenceError", "TypeError", "SyntaxError", "EvalError", "URIError", "AggregateError", "SuppressedError",
    "DisposableStack", "AsyncDisposableStack", "Reflect", "Promise", "encodeURI", "encodeURIComponent", "decodeURI",
    "decodeURIComponent", "WeakRef", "WeakMap", "WeakSet", "Iterator", "Atomics", "FinalizationRegistry", "escape",
    "unescape", "Intl", "Temporal", "console",
];

/// What the prototypes of the primitives have in the language and not here yet, in the fork's order. Without these a
/// program that calls `(5).toFixed(2)` would be told there is no such function, or be handed `Object.prototype`'s
/// `toString`.
const ABSENT_ON_STRINGS: &[&str] = &[
    "trimStart", "trimEnd", "charAt", "charCodeAt", "codePointAt", "toString", "concat", "repeat", "slice", "startsWith",
    "endsWith", "includes", "indexOf", "isWellFormed", "lastIndexOf", "localeCompare", "match", "normalize", "padEnd",
    "padStart", "trim", "toLowerCase", "toUpperCase", "toWellFormed", "toLocaleLowerCase", "toLocaleUpperCase", "substring",
    "split", "valueOf", "matchAll", "replace", "replaceAll", "search", "at", "trimLeft", "trimRight", "substr", "anchor",
    "big", "blink", "bold", "fixed", "fontcolor", "fontsize", "italics", "link", "small", "strike", "sub", "sup",
    "constructor",
];
const ABSENT_ON_NUMBERS: &[&str] = &["toExponential", "toFixed", "toLocaleString", "toPrecision", "toString", "valueOf", "constructor"];
const ABSENT_ON_BIGINTS: &[&str] = &["toString", "toLocaleString", "valueOf", "constructor"];

/// Adds the library to `vm`'s realm. Call it once, before any program runs.
pub fn install<S: Store>(vm: &Vm<S>) -> Result<(), Halt> {
    let cx = vm.scope();
    let getter = cx.function("", 0, absent_read::<S>)?;
    cx.keep(kept::ABSENT, getter);
    let global = cx.at(intrinsic::GLOBAL);
    absent(&cx, global, GLOBALS)?;
    function::install(&cx)?;
    object::install(&cx)?;
    error::install(&cx)?;
    array::install(&cx)?;
    boolean::install(&cx)?;
    math::install(&cx)?;
    symbol::install(&cx)?;
    absent(&cx, cx.at(intrinsic::STRING_PROTO), ABSENT_ON_STRINGS)?;
    iterator::install(&cx)?;
    absent(&cx, cx.at(intrinsic::NUMBER_PROTO), ABSENT_ON_NUMBERS)?;
    absent(&cx, cx.at(intrinsic::BIGINT_PROTO), ABSENT_ON_BIGINTS)?;
    // The realm made `print` before any of these; the fork's shell adds it after them.
    let print = cx.get(global, names::PRINT)?;
    cx.delete(global, names::PRINT)?;
    cx.define(global, names::PRINT, print, Attrs::DATA)
}

/// Marks each of `names` on `object` as a standard property that is not built yet. Reading it stops the program as
/// unsupported, and so does asking for its descriptor or redefining it ([`is_absent`]). Assigning to it does what
/// assigning to the real one would, where that can be known.
fn absent<S: Store>(cx: &Scope<'_, S>, object: Local, names: &[&str]) -> Result<(), Halt> {
    for name in names {
        absent_at(cx, object, cx.key(name)?)?;
    }
    Ok(())
}

/// As [`absent`], for one key, which may be a symbol.
fn absent_at<S: Store>(cx: &Scope<'_, S>, object: Local, key: Key) -> Result<(), Halt> {
    let each = cx.child();
    let setter = each.closure("", 1, absent_write::<S>, false, 2)?;
    each.set_slot(setter, 0, object);
    each.set_slot(setter, 1, each.key_value(key)?);
    each.define_accessor(object, key, each.at(kept::ABSENT), setter, Attrs::CONFIGURABLE)
}

fn absent_read<'s, S: Store>(_: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    Err(Halt::Unsupported("a built-in that is not there yet"))
}

/// Whether `object`'s own property `key` stands for a built-in that is not there yet.
fn is_absent<S: Store>(cx: &Scope<'_, S>, object: Local, key: Key) -> Result<bool, Halt> {
    let scope = cx.child();
    Ok(matches!(scope.own(object, key)?, Some((attrs, getter, _)) if attrs.accessor() && scope.same(getter, scope.at(kept::ABSENT))))
}

/// The real property is a writable, configurable data property that is not enumerable. Assigning to it on the object
/// that has it changes its value; assigning through an object that inherits it gives that object a property of its
/// own. Whatever else could happen (a primitive receiver, an object that takes no new property, a holder that was
/// sealed) depends on the caller's strictness, which a setter is not told: the program stops.
fn absent_write<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let holder = cx.slot(args.callee(), 0)?;
    let key = cx.to_key(cx.slot(args.callee(), 1)?)?;
    let receiver = args.this();
    let done = if !cx.is_object(receiver) {
        false
    } else if cx.same(receiver, holder) {
        let ours = matches!(cx.own(holder, key)?, Some((attrs, ..)) if attrs.configurable());
        if ours {
            cx.define(holder, key, args.get(0), Attrs::HIDDEN)?;
        }
        ours
    } else {
        cx.create(receiver, key, args.get(0))?
    };
    if done {
        Ok(cx.undefined())
    } else {
        Err(Halt::Unsupported("assigning to a built-in that is not there yet"))
    }
}

/// One name of a built-in object: a method's `length` and code, or `None` for one that is not built yet.
type Member<'a, S> = (&'a str, Option<(u32, NativeFn<S>)>);

/// A method that is built.
fn built<S: Store>(name: &str, length: u32, function: NativeFn<S>) -> Member<'_, S> {
    (name, Some((length, function)))
}

/// A standard method that is not built yet.
fn lacking<S: Store>(name: &str) -> Member<'_, S> {
    (name, None)
}

/// Gives `object` each of `members`, in that order: the order is the fork's, and a program can list an object's names.
fn members<S: Store>(cx: &Scope<'_, S>, object: Local, members: &[Member<'_, S>]) -> Result<(), Halt> {
    for (name, member) in members {
        match member {
            Some((length, function)) => cx.method(object, name, *length, *function)?,
            None => absent(cx, object, &[name])?,
        }
    }
    Ok(())
}

/// Moves a function's `length` and `name`, which it was made with, behind whatever `between` adds: where the fork's
/// built-in functions that have other properties keep them.
fn names_last<S: Store>(cx: &Scope<'_, S>, function: Local, between: impl FnOnce() -> Result<(), Halt>) -> Result<(), Halt> {
    let scope = cx.child();
    let (length, name) = (scope.get(function, names::LENGTH)?, scope.get(function, names::NAME)?);
    scope.delete(function, names::LENGTH)?;
    scope.delete(function, names::NAME)?;
    between()?;
    scope.define(function, names::LENGTH, length, Attrs::CONFIGURABLE)?;
    scope.define(function, names::NAME, name, Attrs::CONFIGURABLE)
}

/// Makes `value` the global `name`, as a built-in global is: writable and configurable, not enumerable.
fn global<S: Store>(cx: &Scope<'_, S>, name: &str, value: Local) -> Result<(), Halt> {
    cx.define(cx.at(intrinsic::GLOBAL), cx.key(name)?, value, Attrs::HIDDEN)
}

/// A constructor named `name`, as the global of that name: its `statics`, then `length`, `name` and a `prototype`
/// that is `proto`. The caller gives `proto` its `constructor` ([`link`]) when the prototype's other names are in.
fn constructor<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    name: &str,
    length: u32,
    function: NativeFn<S>,
    proto: Local,
    statics: &[Member<'_, S>],
) -> Out<'s> {
    let f = cx.constructor(name, length, function)?;
    if !statics.is_empty() {
        names_last(cx, f, || members(cx, f, statics))?;
    }
    cx.define(f, names::PROTOTYPE, proto, Attrs::NONE)?;
    global(cx, name, f)?;
    Ok(f)
}

/// `proto.constructor`, which the fork's prototypes have after their methods.
fn link<S: Store>(cx: &Scope<'_, S>, proto: Local, constructor: Local) -> Result<(), Halt> {
    cx.define(proto, names::CONSTRUCTOR, constructor, Attrs::HIDDEN)
}

/// `LengthOfArrayLike`.
fn length_of<S: Store>(cx: &Scope<'_, S>, object: Local) -> Result<u64, Halt> {
    let scope = cx.child();
    let length = scope.get(object, names::LENGTH)?;
    scope.to_length(length)
}

/// The key of element `index` of an array-like, which may be past what an array index can be.
fn element<S: Store>(cx: &Scope<'_, S>, index: u64) -> Result<Key, Halt> {
    match u32::try_from(index) {
        Ok(i) if i != u32::MAX => Ok(Key::Index(i)),
        _ => cx.key(&index.to_string()),
    }
}

/// `CreateListFromArrayLike`.
fn list_from<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local, what: &str) -> Result<Vec<Local<'s>>, Halt> {
    if !cx.is_object(value) {
        return Err(cx.type_error(what));
    }
    let length = length_of(cx, value)?;
    // Each element takes a register until the call is made: more than the stack holds cannot be passed.
    if length > 65_535 {
        return Err(cx.range_error("Maximum call stack size exceeded"));
    }
    let mut list = Vec::new();
    for i in 0..length {
        cx.charge(1)?;
        list.push(cx.get(value, element(cx, i)?)?);
    }
    Ok(list)
}

/// The object a constructor called by `new` makes: its prototype is the `prototype` of what `new` was applied to
/// when that is an object, and the realm's own otherwise (`OrdinaryCreateFromConstructor`).
fn create_from<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, default: usize, class: sg_vm::Class, slots: u8) -> Out<'s> {
    let mut proto = cx.at(default);
    if let Some(target) = args.new_target() {
        let own = cx.get(target, names::PROTOTYPE)?;
        if cx.is_object(own) {
            proto = own;
        }
    }
    cx.object_with(proto, class, slots)
}
