//! sg-builtins: the language's built-in objects, written against `sg-vm`'s interface for native code.
//!
//! [`install`] adds them to a new realm. A function here takes its arguments as rooted [`Local`]s and roots whatever
//! it makes in the [`Scope`] it is handed. Where the specification needs something the engine does not have yet
//! (symbols, iterators), the function stops the program as unsupported instead of answering without it.
//!
//! One file for each global. A part that is not built yet has its file already, with an `install` that marks what
//! is missing, and its registers in [`kept`]: building it changes that file and no line here. `ADDING.md` in this
//! crate says how.
#![forbid(unsafe_code)]

mod array;
mod bigint;
mod boolean;
mod buffer;
mod date;
mod error;
mod fdlibm;
mod function;
mod iterator;
mod glibc;
mod global;
mod json;
mod map;
mod math;
mod message;
mod number;
mod object;
mod promise;
mod reflect;
mod regexp;
mod set;
mod sort;
mod string;
mod symbol;

pub use promise::{announce, end_of_turn, late_handlers};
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
    /// The arrays `join` is at work on, outermost first.
    pub const JOINING: usize = LIBRARY + 11;
    /// `Symbol.for`'s registry: an object with a symbol by each key, and one with the key by each symbol.
    pub const SYMBOL_BY_KEY: usize = LIBRARY + 12;
    pub const KEY_BY_SYMBOL: usize = LIBRARY + 13;
    /// Two registers for each part of the library that is not built yet, to use as its file sees fit: this one and
    /// the next. The last of them is `LIBRARY + 35`, and the realm has registers up to `intrinsic::FIRST_JOB`. A part that uses
    /// its registers takes the `allow` off its line.
    /// The text of the last match, and what `RegExp.input` gives.
    pub const REGEXP_SUBJECT: usize = LIBRARY + 14;
    pub const REGEXP_INPUT: usize = LIBRARY + 15;
    pub const DATE: usize = LIBRARY + 16;
    #[allow(dead_code)]
    pub const GLOBAL: usize = LIBRARY + 18;
    #[allow(dead_code)]
    pub const JSON: usize = LIBRARY + 20;
    pub const MAP: usize = LIBRARY + 22;
    #[allow(dead_code)]
    pub const NUMBER: usize = LIBRARY + 24;
    /// `Promise.prototype` and `Promise`.
    pub const PROMISE: usize = LIBRARY + 26;
    /// The prototypes of what an iterator's lazy methods and `Iterator.from` make.
    pub const ITERATOR_HELPER_PROTO: usize = LIBRARY + 28;
    pub const WRAPPED_ITERATOR_PROTO: usize = LIBRARY + 29;
    /// `RegExp.prototype`, and its `exec` as the realm made it.
    pub const REGEXP: usize = sg_vm::intrinsic::REGEXP_PROTO;
    pub const REGEXP_EXEC: usize = REGEXP + 1;
    pub const SET: usize = LIBRARY + 32;
    pub const STRING: usize = LIBRARY + 34;
    /// `%IteratorPrototype%` and `%ArrayIteratorPrototype%`.
    pub const ITERATOR_PROTO: usize = LIBRARY + 36;
    pub const ARRAY_ITERATOR_PROTO: usize = LIBRARY + 37;
    /// `Error.prototype.toString` as the realm made it, whatever the property holds later.
    pub const ERROR_TO_STRING: usize = LIBRARY + 38;
    pub const AGGREGATE_ERROR_PROTO: usize = LIBRARY + 39;
    pub const BUFFER: usize = LIBRARY + 40;
    /// The lists of rejected promises, see `promise/rejected.rs`.
    pub const REJECTED: usize = LIBRARY + 45;
}

/// Every global of the language, in the order V8's global object has them. Each starts as a name that is not built
/// yet: reading one stops the program as unsupported, since a program that asks whether `Map` exists must not be
/// told that it does not. What is built then takes its place in the order; the four the realm made already are
/// moved to theirs. After these comes `print`.
const GLOBALS: &[&str] = &[
    "Object", "Function", "Array", "Number", "parseFloat", "parseInt", "Infinity", "NaN", "undefined", "Boolean", "String",
    "Symbol", "Date", "Promise", "RegExp", "Error", "AggregateError", "EvalError", "RangeError", "ReferenceError",
    "SyntaxError", "TypeError", "URIError", "globalThis", "JSON", "Math", "Intl", "ArrayBuffer", "Atomics", "Uint8Array",
    "Int8Array", "Uint16Array", "Int16Array", "Uint32Array", "Int32Array", "BigUint64Array", "BigInt64Array",
    "Uint8ClampedArray", "Float32Array", "Float64Array", "DataView", "Map", "BigInt", "Set", "Iterator", "WeakMap", "WeakSet",
    "Proxy", "Reflect", "FinalizationRegistry", "WeakRef", "decodeURI", "decodeURIComponent", "encodeURI",
    "encodeURIComponent", "escape", "unescape", "eval", "isFinite", "isNaN", "console", "Temporal", "SuppressedError",
    "DisposableStack", "AsyncDisposableStack", "Float16Array", "WebAssembly",
];

/// Adds the library to `vm`'s realm. Call it once, before any program runs.
pub fn install<S: Store>(vm: &Vm<S>) -> Result<(), Halt> {
    let cx = vm.scope();
    cx.keep(kept::JOINING, cx.array()?);
    let global = cx.at(intrinsic::GLOBAL);
    for name in GLOBALS {
        let key = cx.key(name)?;
        if cx.has_own(global, key)? {
            cx.move_last(global, key)?;
        } else {
            absent(&cx, global, &[name])?;
        }
    }
    function::install(&cx)?;
    object::install(&cx)?;
    error::install(&cx)?;
    array::install(&cx)?;
    boolean::install(&cx)?;
    symbol::install(&cx)?;
    math::install(&cx)?;
    // The rest have no order among themselves.
    bigint::install(&cx)?;
    buffer::install(&cx)?;
    date::install(&cx)?;
    global::install(&cx)?;
    json::install(&cx)?;
    map::install(&cx)?;
    number::install(&cx)?;
    promise::install(&cx)?;
    reflect::install(&cx)?;
    regexp::install(&cx)?;
    set::install(&cx)?;
    string::install(&cx)?;
    // The realm made `print` before any of these; a shell adds it after them.
    cx.move_last(global, names::PRINT)
}

/// Marks each of `names` on `object` as a standard property that is not built yet. Reading it stops the program as
/// unsupported, and so does asking for its descriptor or redefining it ([`is_absent`]). Assigning to it does what
/// assigning to the real one would, where that can be known.
fn absent<S: Store>(cx: &Scope<'_, S>, object: Local, names: &[&str]) -> Result<(), Halt> {
    let keys = names.iter().map(|name| cx.key(name)).collect::<Result<Vec<_>, _>>()?;
    absent_keys(cx, object, &keys)
}

/// As [`absent`], for keys that may be symbols.
fn absent_keys<S: Store>(cx: &Scope<'_, S>, object: Local, keys: &[Key]) -> Result<(), Halt> {
    let scope = cx.child();
    let getter = scope.at(intrinsic::NOT_BUILT);
    for &key in keys {
        let each = scope.child();
        let setter = each.closure("", 1, absent_write::<S>, false, 2)?;
        each.set_slot(setter, 0, object);
        each.set_slot(setter, 1, each.key_value(key)?);
        each.define_accessor(object, key, getter, setter, Attrs::CONFIGURABLE)?;
    }
    Ok(())
}

/// Whether `object`'s own property `key` stands for a built-in that is not there yet.
fn is_absent<S: Store>(cx: &Scope<'_, S>, object: Local, key: Key) -> Result<bool, Halt> {
    let scope = cx.child();
    Ok(matches!(scope.own(object, key)?, Some((attrs, getter, _)) if attrs.accessor() && scope.same(getter, scope.at(intrinsic::NOT_BUILT))))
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

/// Gives `object` each of `members`, in that order: the order is V8's, and a program can list an object's names.
fn members<S: Store>(cx: &Scope<'_, S>, object: Local, members: &[Member<'_, S>]) -> Result<(), Halt> {
    for (name, member) in members {
        match member {
            Some((length, function)) => cx.method(object, name, *length, *function)?,
            None => absent(cx, object, &[name])?,
        }
    }
    Ok(())
}

/// Makes `value` the global `name`, as a built-in global is: writable and configurable, not enumerable.
fn global<S: Store>(cx: &Scope<'_, S>, name: &str, value: Local) -> Result<(), Halt> {
    cx.define(cx.at(intrinsic::GLOBAL), cx.key(name)?, value, Attrs::HIDDEN)
}

/// A constructor named `name`, as the global of that name: `length` and `name`, a `prototype` that is `proto`, and
/// then its `statics`. The caller gives `proto` its `constructor` ([`link`]) before the prototype's other names.
fn constructor<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    name: &str,
    length: u32,
    function: NativeFn<S>,
    proto: Local,
    statics: &[Member<'_, S>],
) -> Out<'s> {
    let f = cx.constructor(name, length, function)?;
    cx.define(f, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(cx, f, statics)?;
    global(cx, name, f)?;
    Ok(f)
}

/// `proto.constructor`, which V8's prototypes have before their methods.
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
    // Each element takes a register until the call is made. How many a call can take is this build's own limit, so
    // past it the program stops: a `RangeError` would be an answer, and another engine's limit is not this one.
    if length > 65_535 {
        return Err(Halt::Unsupported("more arguments than a call can take"));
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
    cx.object_with(proto_from(cx, args, default)?, class, slots)
}

/// The prototype [`create_from`] gives it.
fn proto_from<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, default: usize) -> Out<'s> {
    if let Some(target) = args.new_target() {
        let own = cx.get(target, names::PROTOTYPE)?;
        if cx.is_object(own) {
            return Ok(own);
        }
    }
    Ok(cx.at(default))
}
