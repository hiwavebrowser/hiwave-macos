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
mod atomics;
mod bigint;
mod boolean;
mod buffer;
mod console;
mod dataview;
mod date;
mod disposable;
mod dom_exception;
mod error;
mod fdlibm;
mod function;
mod generator;
mod iterator;
mod glibc;
mod global;
mod intl;
mod json;
mod map;
mod math;
mod message;
mod number;
mod object;
mod promise;
mod proxy;
mod reflect;
mod regexp;
mod set;
mod shadow_realm;
mod shared_buffer;
mod sort;
mod string;
mod symbol;
pub(crate) mod temporal;
mod typed;
pub use dom_exception::{dom_exception, install_dom_exception};
pub use error::own_frames;
pub use shared_buffer::install as install_shared_array_buffer;
pub use temporal::tzdb_zone;
pub use typed::{blank_pixels, host_buffer, host_byte_array};
mod weak;

pub use promise::{
    announce, announce_one, clear_rejections, end_of_turn, has_pending_rejections, late_handler_one, late_handlers,
    new_promise, queue_call, queue_microtask, reject_promise, rejection_info, resolve_promise, RejectionInfo,
};
use sg_vm::{intrinsic, kept, names, Args, Attrs, Halt, Key, Local, NativeFn, Scope, Store, Vm};

/// What a native function returns.
type Out<'s> = Result<Local<'s>, Halt>;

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
    if cx.is_undefined(cx.at(kept::JOINING)) {
        cx.keep(kept::JOINING, cx.array()?);
    }
    if cx.is_undefined(cx.at(kept::ATOMICS_WAITERS)) {
        cx.keep(kept::ATOMICS_WAITERS, cx.array()?);
    }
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
    shared_buffer::init(&cx)?;
    typed::install(&cx)?;
    dataview::install(&cx)?;
    atomics::install(&cx)?;
    date::install(&cx)?;
    disposable::install(&cx)?;
    generator::install(&cx)?;
    global::install(&cx)?;
    intl::install(&cx)?;
    // Keeps functions of `Function.prototype` and of the global object.
    console::install(&cx)?;
    json::install(&cx)?;
    map::install(&cx)?;
    number::install(&cx)?;
    promise::install(&cx)?;
    proxy::install(&cx)?;
    reflect::install(&cx)?;
    regexp::install(&cx)?;
    set::install(&cx)?;
    shadow_realm::install(&cx)?;
    string::install(&cx)?;
    temporal::install(&cx)?;
    weak::install(&cx)?;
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
    if cx.class(object) == sg_vm::Class::Proxy {
        return Ok(false);
    }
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
    let done = if !cx.is_object(receiver) || cx.class(receiver) == sg_vm::Class::Proxy {
        false
    } else if cx.same(receiver, holder) {
        let own = cx.own(holder, key)?.map(|(attrs, ..)| attrs);
        let ours = own.is_some_and(Attrs::configurable);
        let enumerable = own.is_some_and(Attrs::enumerable);
        if ours {
            let attrs = if enumerable { Attrs::DATA } else { Attrs::HIDDEN };
            cx.define(holder, key, args.get(0), attrs)?;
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
    if cx.store().class(cx.peek(object)) == sg_vm::Class::Array {
        // Its own property, always a number, and nothing can take its place.
        return Ok(cx.store().length(cx.peek(object)).into());
    }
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

// These are handles to rooted values, never raw pointers across getter calls.
enum ArgumentList<'s> {
    Short([Local<'s>; 8], usize),
    Long(Vec<Local<'s>>),
}

impl<'s> ArgumentList<'s> {
    fn gather(len: usize, mut get: impl FnMut(usize) -> Result<Local<'s>, Halt>) -> Result<Self, Halt> {
        let mut short = [Local::undefined(); 8];
        if len <= short.len() {
            for (i, slot) in short[..len].iter_mut().enumerate() {
                *slot = get(i)?;
            }
            return Ok(Self::Short(short, len));
        }
        let mut list = Vec::with_capacity(len.min(1024));
        for i in 0..len {
            list.push(get(i)?);
        }
        Ok(Self::Long(list))
    }
}

impl<'s> std::ops::Deref for ArgumentList<'s> {
    type Target = [Local<'s>];

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Short(items, n) => &items[..*n],
            Self::Long(items) => items,
        }
    }
}

/// `CreateListFromArrayLike`.
fn list_from<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local, what: &str) -> Result<ArgumentList<'s>, Halt> {
    if !cx.is_object(value) {
        return Err(cx.type_error(what));
    }
    let length = length_of(cx, value)?;
    if cx.vm().allow_unworded_messages() {
        if length > (1 << 27) {
            return Err(cx.range_error("Invalid array length"));
        }
        if length > (1 << 17) {
            // Read elements up to ~200k so getters run as in Chrome, then throw RangeError.
            if length <= 200_000 {
                for i in 0..length {
                    let each = cx.child();
                    each.charge(1)?;
                    let _ = each.get(value, element(&each, i)?)?;
                }
            }
            return Err(cx.range_error("Maximum call stack size exceeded"));
        }
    } else if length > 65_535 {
        // Each element takes a register until the call is made. How many a call can take is this build's own limit, so
        // past it the program stops: a `RangeError` would be an answer, and another engine's limit is not this one.
        return Err(Halt::Unsupported("more arguments than a call can take"));
    }
    ArgumentList::gather(length as usize, |i| {
        cx.charge(1)?;
        cx.get(value, element(cx, i as u64)?)
    })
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
