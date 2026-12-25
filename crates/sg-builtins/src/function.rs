//! `Function` and `Function.prototype`.
use crate::{built, constructor, kept, link, list_from, members, Out};
use sg_vm::{intrinsic, names, Args, Attrs, Halt, Key, Kind, Local, Scope, Store};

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
    // The prototype is a function itself, so it has a `length` and a `name` already.
    // V8's are four functions of their own, and what they answer depends on the function asked about and on the
    // calls under way.
    link(&cx, proto, function)?;
    members(&cx, proto, &on_prototype)?;
    let has_instance = cx.function("[Symbol.hasInstance]", 1, has_instance::<S>)?;
    cx.define(proto, Key::HAS_INSTANCE, has_instance, Attrs::NONE)?;
    for name in ["arguments", "caller"] {
        let each = cx.child();
        let getter = each.function(&format!("get {name}"), 0, caller_or_arguments::<S>)?;
        let setter = each.function(&format!("set {name}"), 1, caller_or_arguments::<S>)?;
        each.define_accessor(proto, each.key(name)?, getter, setter, Attrs::CONFIGURABLE)?;
    }
    Ok(())
}

/// `Function.prototype[Symbol.hasInstance]`: what `instanceof` asks when the function has no other answer.
fn has_instance<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(cx.ordinary_has_instance(args.this(), args.get(0))?))
}

/// `f.caller` and `f.arguments`, read or assigned: in V8 `null` for a sloppy function that is not running, the
/// caller or the arguments for one that is, and a `TypeError` for the rest. None of that is kept here.
fn caller_or_arguments<'s, S: Store>(_: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    Err(Halt::Unsupported("a function's caller or arguments"))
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
    if let Some(new_target) = args.new_target() {
        // `new` on the bound function itself is `new` on what it stands for; a class that extends it stays the
        // class.
        let new_target = if cx.same(new_target, f) { target } else { new_target };
        cx.construct_as(target, new_target, &list)
    } else {
        cx.call(target, this, &list)
    }
}

/// `Function.prototype.toString`. A function in native code prints as one, under the name it was made with (a bound
/// function has none), whatever its `name` holds now; a program's function prints as its source text, which the
/// engine does not keep yet.
fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let f = callable(cx, &args, "toString")?;
    let Some(name) = cx.native_name(f) else { return Err(Halt::Unsupported("a function's source text")) };
    cx.string(&format!("function {name}() {{ [native code] }}"))
}
