//! sg-builtins: the language's built-in objects, written against `sg-vm`'s interface for native code.
//!
//! [`install`] adds them to a new realm. A function here takes its arguments as rooted [`Local`]s and roots whatever
//! it makes in the [`Scope`] it is handed. Where the specification needs something the engine does not have yet
//! (symbols, iterators), the function stops the program as unsupported instead of answering without it.
#![forbid(unsafe_code)]

mod array;
mod error;
mod function;
mod object;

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
}

/// The globals a program finds in the fork and not here yet: the standard ones, and the fork's own `console` and
/// `TypedArray`. Reading one stops the program as unsupported: a program that asks whether `Map` exists must not be
/// told that it does not.
const ABSENT_GLOBALS: &[&str] = &[
    "AggregateError",
    "ArrayBuffer",
    "AsyncDisposableStack",
    "Atomics",
    "BigInt",
    "BigInt64Array",
    "BigUint64Array",
    "Boolean",
    "DataView",
    "Date",
    "DisposableStack",
    "FinalizationRegistry",
    "Float16Array",
    "Float32Array",
    "Float64Array",
    "Int16Array",
    "Int32Array",
    "Int8Array",
    "Intl",
    "Iterator",
    "JSON",
    "Map",
    "Math",
    "Number",
    "Promise",
    "Proxy",
    "Reflect",
    "RegExp",
    "Set",
    "SharedArrayBuffer",
    "String",
    "SuppressedError",
    "Symbol",
    "Temporal",
    "TypedArray",
    "Uint16Array",
    "Uint32Array",
    "Uint8Array",
    "Uint8ClampedArray",
    "WeakMap",
    "WeakRef",
    "WeakSet",
    "console",
    "decodeURI",
    "decodeURIComponent",
    "encodeURI",
    "encodeURIComponent",
    "escape",
    "eval",
    "isFinite",
    "isNaN",
    "parseFloat",
    "parseInt",
    "unescape",
];

/// What the prototypes of the primitives have in the language and not here yet. Without these a program that calls
/// `(5).toFixed(2)` would be told there is no such function, or be handed `Object.prototype`'s `toString`.
const ABSENT_ON_STRINGS: &[&str] = &[
    "anchor", "at", "big", "blink", "bold", "charAt", "charCodeAt", "codePointAt", "concat", "constructor", "endsWith",
    "fixed", "fontcolor", "fontsize", "includes", "indexOf", "isWellFormed", "italics", "lastIndexOf", "link",
    "localeCompare", "match", "matchAll", "normalize", "padEnd", "padStart", "repeat", "replace", "replaceAll", "search",
    "slice", "small", "split", "startsWith", "strike", "sub", "substr", "substring", "sup", "toLocaleLowerCase",
    "toLocaleUpperCase", "toLowerCase", "toString", "toUpperCase", "toWellFormed", "trim", "trimEnd", "trimLeft",
    "trimRight", "trimStart", "valueOf",
];
const ABSENT_ON_NUMBERS: &[&str] = &["constructor", "toExponential", "toFixed", "toLocaleString", "toPrecision", "toString", "valueOf"];
const ABSENT_ON_BOOLEANS: &[&str] = &["constructor", "toString", "valueOf"];
const ABSENT_ON_SYMBOLS: &[&str] = &["constructor", "description", "toString", "valueOf"];
const ABSENT_ON_BIGINTS: &[&str] = &["constructor", "toLocaleString", "toString", "valueOf"];

/// Adds the library to `vm`'s realm. Call it once, before any program runs.
pub fn install<S: Store>(vm: &Vm<S>) -> Result<(), Halt> {
    let cx = vm.scope();
    let getter = cx.function("", 0, absent_read::<S>)?;
    cx.keep(kept::ABSENT, getter);
    object::install(&cx)?;
    function::install(&cx)?;
    error::install(&cx)?;
    array::install(&cx)?;
    absent(&cx, cx.at(intrinsic::STRING_PROTO), ABSENT_ON_STRINGS)?;
    absent(&cx, cx.at(intrinsic::NUMBER_PROTO), ABSENT_ON_NUMBERS)?;
    absent(&cx, cx.at(intrinsic::BOOLEAN_PROTO), ABSENT_ON_BOOLEANS)?;
    absent(&cx, cx.at(intrinsic::SYMBOL_PROTO), ABSENT_ON_SYMBOLS)?;
    absent(&cx, cx.at(intrinsic::BIGINT_PROTO), ABSENT_ON_BIGINTS)?;
    absent(&cx, cx.at(intrinsic::GLOBAL), ABSENT_GLOBALS)
}

/// Marks each of `names` on `object` as a standard property that is not built yet. Reading it stops the program as
/// unsupported, and so does asking for its descriptor or redefining it ([`is_absent`]). Assigning to it does what
/// assigning to the real one would, where that can be known.
fn absent<S: Store>(cx: &Scope<'_, S>, object: Local, names: &[&str]) -> Result<(), Halt> {
    let scope = cx.child();
    let getter = scope.at(kept::ABSENT);
    for name in names {
        let each = scope.child();
        let setter = each.closure("", 1, absent_write::<S>, false, 2)?;
        each.set_slot(setter, 0, object);
        each.set_slot(setter, 1, each.string(name)?);
        each.define_accessor(object, each.key(name)?, getter, setter, Attrs::CONFIGURABLE)?;
    }
    Ok(())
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

/// Defines each of `methods` on `object` as a built-in method: its name, its `length`, the code.
fn methods<S: Store>(cx: &Scope<'_, S>, object: Local, methods: &[(&str, u32, NativeFn<S>)]) -> Result<(), Halt> {
    for (name, length, function) in methods {
        cx.method(object, name, *length, *function)?;
    }
    Ok(())
}

/// Makes `value` the global `name`, as a built-in global is: writable and configurable, not enumerable.
fn global<S: Store>(cx: &Scope<'_, S>, name: &str, value: Local) -> Result<(), Halt> {
    cx.define(cx.at(intrinsic::GLOBAL), cx.key(name)?, value, Attrs::HIDDEN)
}

/// A constructor named `name` whose `prototype` is `proto`, as the global of that name.
fn constructor<'s, S: Store>(cx: &'s Scope<'_, S>, name: &str, length: u32, function: NativeFn<S>, proto: Local) -> Out<'s> {
    let f = cx.constructor(name, length, function)?;
    cx.define(f, names::PROTOTYPE, proto, Attrs::NONE)?;
    cx.define(proto, names::CONSTRUCTOR, f, Attrs::HIDDEN)?;
    global(cx, name, f)?;
    Ok(f)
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
