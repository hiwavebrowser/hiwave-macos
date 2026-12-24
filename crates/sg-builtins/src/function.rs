//! `Function` and `Function.prototype`.
use crate::{built, constructor, kept, link, list_from, members, names_last, Out};
use sg_vm::{intrinsic, names, symbols, Args, Attrs, Halt, Key, Kind, Local, Scope, Store};

/// A bound function's own values: what it calls, the `this` it passes, and an array of the arguments it passes first.
const TARGET: u8 = 0;
const THIS: u8 = 1;
const ARGUMENTS: u8 = 2;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.at(intrinsic::FUNCTION_PROTO);
    let function = constructor(&cx, "Function", 1, construct::<S>, proto, &[])?;
    cx.keep(kept::FUNCTION, function);
    let on_prototype =
        [built("apply", 2, apply::<S>), built("bind", 1, bind::<S>), built("call", 1, call::<S>), built("toString", 0, to_string::<S>)];
    // The prototype is a function itself.
    names_last(&cx, proto, || {
        members(&cx, proto, &on_prototype)?;
        let thrower = cx.at(intrinsic::THROW_TYPE_ERROR);
        for name in ["caller", "arguments"] {
            cx.define_accessor(proto, cx.key(name)?, thrower, thrower, Attrs::CONFIGURABLE)?;
        }
        link(&cx, proto, function)
    })?;
    let has_instance = cx.function("[Symbol.hasInstance]", 1, has_instance::<S>)?;
    cx.define(proto, symbols::HAS_INSTANCE, has_instance, Attrs::NONE)
}

fn has_instance<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(cx.ordinary_has_instance(args.this(), args.get(0))?))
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
