//! `Function` and `Function.prototype`.
use crate::{constructor, kept, list_from, methods, Out};
use sg_vm::{intrinsic, names, Args, Attrs, Halt, Key, Kind, Local, NativeFn, Scope, Store};

/// A bound function's own values: what it calls, the `this` it passes, and an array of the arguments it passes first.
const TARGET: u8 = 0;
const THIS: u8 = 1;
const ARGUMENTS: u8 = 2;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.at(intrinsic::FUNCTION_PROTO);
    let function = constructor(&cx, "Function", 1, construct::<S>, proto)?;
    cx.keep(kept::FUNCTION, function);
    let on_prototype: [(&str, u32, NativeFn<S>); 4] =
        [("apply", 2, apply::<S>), ("bind", 1, bind::<S>), ("call", 1, call::<S>), ("toString", 0, to_string::<S>)];
    methods(&cx, proto, &on_prototype)?;
    // `%ThrowTypeError%`: one function per realm, which nothing can change, behind both properties.
    let thrower = cx.closure("", 0, throw_type_error::<S>, false, 0)?;
    cx.define(thrower, names::LENGTH, cx.int(0), Attrs::NONE)?;
    cx.define(thrower, names::NAME, cx.string("")?, Attrs::NONE)?;
    cx.prevent_extensions(thrower);
    for name in ["arguments", "caller"] {
        cx.define_accessor(proto, cx.key(name)?, thrower, thrower, Attrs::CONFIGURABLE)?;
    }
    Ok(())
}

fn throw_type_error<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    Err(cx.type_error("'caller' and 'arguments' may not be read or written on a function"))
}

/// `Function(...)` compiles its arguments, and the engine has no compiler at run time yet.
fn construct<'s, S: Store>(_: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    Err(Halt::Unsupported("the Function constructor"))
}

fn callable<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>, method: &str) -> Result<Local<'s>, Halt> {
    let f = args.this();
    if cx.is_callable(f) {
        Ok(f)
    } else {
        Err(cx.type_error(&format!("Function.prototype.{method} called on a value that is not a function")))
    }
}

fn apply<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let f = callable(cx, &args, "apply")?;
    let list = args.get(1);
    if cx.is_nullish(list) {
        return cx.call(f, args.get(0), &[]);
    }
    let list = list_from(cx, list, "CreateListFromArrayLike called on non-object")?;
    cx.call(f, args.get(0), &list)
}

fn call<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let f = callable(cx, &args, "call")?;
    let rest: Vec<Local> = (1..args.len()).map(|i| args.get(i)).collect();
    cx.call(f, args.get(0), &rest)
}

fn bind<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let target = callable(cx, &args, "bind")?;
    let bound = cx.standing_for(target, bound::<S>, cx.is_constructor(target), 3)?;
    let proto = cx.proto(target)?;
    cx.set_proto(bound, proto);
    cx.set_slot(bound, THIS, args.get(0));
    let first: Vec<Local> = (1..args.len()).map(|i| args.get(i)).collect();
    let kept_arguments = cx.array_of(&first)?;
    cx.set_slot(bound, ARGUMENTS, kept_arguments);

    let mut length = 0.0;
    if cx.has_own(target, names::LENGTH)? {
        let target_length = cx.get(target, names::LENGTH)?;
        if matches!(cx.kind(target_length), Kind::Int32 | Kind::Double) {
            let n = cx.to_number(target_length)?;
            length = if n == f64::INFINITY {
                n
            } else if n == f64::NEG_INFINITY {
                0.0
            } else {
                (cx.to_integer(target_length)? - first.len() as f64).max(0.0)
            };
        }
    }
    cx.define(bound, names::LENGTH, cx.number(length), Attrs::CONFIGURABLE)?;
    let target_name = cx.get(target, names::NAME)?;
    let mut name: Vec<u16> = "bound ".encode_utf16().collect();
    if cx.is_string(target_name) {
        name.extend(cx.units(target_name));
    }
    cx.define(bound, names::NAME, cx.string_units(&name)?, Attrs::CONFIGURABLE)?;
    Ok(bound)
}

/// What a bound function runs.
fn bound<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let f = args.callee();
    let target = cx.slot(f, TARGET)?;
    let this = cx.slot(f, THIS)?;
    let first = cx.slot(f, ARGUMENTS)?;
    let mut list = Vec::new();
    for i in 0..cx.array_length(first) {
        list.push(cx.get(first, Key::Index(i))?);
    }
    list.extend(args.iter());
    if args.new_target().is_some() {
        cx.construct(target, &list)
    } else {
        cx.call(target, this, &list)
    }
}

/// `Function.prototype.toString`. A function in native code prints as one; a program's function prints as its
/// source text, which the engine does not keep yet.
fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let f = callable(cx, &args, "toString")?;
    if !cx.is_native(f) {
        return Err(Halt::Unsupported("a function's source text"));
    }
    let name = cx.get(f, names::NAME)?;
    let name = if cx.is_string(name) { String::from_utf16_lossy(&cx.units(name)) } else { String::new() };
    cx.string(&format!("function {name}() {{ [native code] }}"))
}
