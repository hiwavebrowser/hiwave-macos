//! `Function` and `Function.prototype`.
use crate::{built, constructor, kept, link, list_from, members, Out};
use sg_vm::{intrinsic, names, Args, Attrs, Class, DynamicFunctionKind, Halt, Key, Kind, Local, Scope, Store};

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
    if let Ok(call_fn) = cx.get(proto, cx.key("call")?) {
        cx.register_function_call(call_fn);
    }
    let has_instance = cx.has_instance_function()?;
    cx.define(proto, Key::HAS_INSTANCE, has_instance, Attrs::NONE)?;
    let args_get = cx.function("get arguments", 0, get_arguments::<S>)?;
    let args_set = cx.function("set arguments", 1, set_caller_or_arguments::<S>)?;
    cx.define_accessor(proto, cx.key("arguments")?, args_get, args_set, Attrs::CONFIGURABLE)?;
    let caller_get = cx.function("get caller", 0, get_caller::<S>)?;
    let caller_set = cx.function("set caller", 1, set_caller_or_arguments::<S>)?;
    cx.define_accessor(proto, cx.key("caller")?, caller_get, caller_set, Attrs::CONFIGURABLE)?;
    Ok(())
}

const RESTRICTED: &str =
    "'caller', 'callee', and 'arguments' properties may not be accessed on strict mode functions or the arguments objects for calls to them";

/// `Function.prototype.caller` getter: throws `TypeError` for non-sloppy functions; returns the immediate
/// non-strict JS caller of the innermost active activation of `this`, or `null` when idle / top-level / strict / native.
fn get_caller<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let target = args.this();
    if !cx.is_sloppy_function(target) {
        return Err(cx.type_error(RESTRICTED));
    }
    Ok(cx.active_caller(target).unwrap_or_else(|| cx.null()))
}

/// `Function.prototype.arguments` getter: throws `TypeError` for non-sloppy functions; returns an arguments object
/// for the innermost active activation of `this`, or `null` when idle.
fn get_arguments<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let target = args.this();
    if !cx.is_sloppy_function(target) {
        return Err(cx.type_error(RESTRICTED));
    }
    let Some((base, f, argc)) = cx.active_arguments(target) else {
        return Ok(cx.null());
    };
    let object = cx.object_with(cx.at(intrinsic::OBJECT_PROTO), Class::Arguments, 2)?;
    if f.flags.arguments {
        let existing = cx.register_slot(base + 2 + u32::from(f.params));
        let len = cx.to_number(cx.get(existing, names::LENGTH)?)? as u32;
        for i in 0..len {
            let each = cx.child();
            let v = each.get(existing, Key::Index(i))?;
            each.define(object, Key::Index(i), v, Attrs::DATA)?;
        }
        cx.define(object, names::LENGTH, cx.int(len as i32), Attrs::HIDDEN)?;
    } else {
        let given = argc.min(u32::from(f.params));
        for i in 0..given {
            let v = cx.register_slot(base + 2 + i);
            cx.define(object, Key::Index(i), v, Attrs::DATA)?;
        }
        cx.define(object, names::LENGTH, cx.int(argc as i32), Attrs::HIDDEN)?;
    }
    cx.define(object, Key::ITERATOR, cx.at(intrinsic::ARRAY_VALUES), Attrs::HIDDEN)?;
    cx.define(object, names::CALLEE, target, Attrs::HIDDEN)?;
    Ok(object)
}

/// `Function.prototype.caller` and `Function.prototype.arguments` setters: throw `TypeError` for non-sloppy
/// functions, and are a no-op returning `undefined` for sloppy ordinary functions.
fn set_caller_or_arguments<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if !cx.is_sloppy_function(args.this()) {
        return Err(cx.type_error(RESTRICTED));
    }
    Ok(cx.undefined())
}

/// `CreateDynamicFunction` (ECMA-262 §20.2.1.1.1) shared by `Function`, `GeneratorFunction`, `AsyncFunction`, and
/// `AsyncGeneratorFunction`.
pub(crate) fn create_dynamic<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    args: &Args<'s>,
    kind: DynamicFunctionKind,
) -> Out<'s> {
    let (params, body) = if args.is_empty() {
        (String::new(), String::new())
    } else {
        let last = args.len() - 1;
        let mut params = String::new();
        for i in 0..last {
            if i > 0 {
                params.push(',');
            }
            let units = cx.to_units(args.get(i))?;
            params.push_str(&String::from_utf16_lossy(&units));
        }
        let body_units = cx.to_units(args.get(last))?;
        (params, String::from_utf16_lossy(&body_units))
    };
    let func = cx.dynamic_function(kind, &params, &body)?;
    if let Some(new_target) = args.new_target() {
        if !cx.same(new_target, args.callee()) {
            let proto = cx.get(new_target, names::PROTOTYPE)?;
            if cx.is_object(proto) {
                cx.set_proto(func, proto)?;
            }
        }
    }
    Ok(func)
}

/// `Function(...)` / `new Function(...)`.
fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    create_dynamic(cx, &args, DynamicFunctionKind::Normal)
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
        return cx.call_through(&args, f, args.get(0), &[]);
    }
    if let Some(res) = cx.try_call_dense_array(&args, f, args.get(0), list) {
        return res;
    }
    let list = list_from(cx, list, "CreateListFromArrayLike called on non-object")?;
    cx.call_through(&args, f, args.get(0), &list)
}

fn call<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let f = callable(cx, &args, "call")?;
    cx.call_args_tail(f, args.get(0), &args, 1)
}

fn bind<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let target = callable(cx, &args, "bind")?;
    let bound = cx.standing_for(target, bound::<S>, cx.is_constructor(target), 3)?;
    let proto = cx.proto(target)?;
    cx.set_proto(bound, proto)?;
    cx.set_slot(bound, THIS, args.get(0));
    let bound_argc = args.len().saturating_sub(1);
    if bound_argc == 0 {
        cx.set_slot(bound, ARGUMENTS, cx.undefined());
    } else {
        let first = crate::ArgumentList::gather(bound_argc, |i| Ok(args.get(i + 1)))?;
        let kept_arguments = cx.array_of(&first)?;
        cx.set_slot(bound, ARGUMENTS, kept_arguments);
    }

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
                (cx.to_integer(target_length)? - bound_argc as f64).max(0.0)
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

/// What a bound function runs. Unwinds chained `.bind()` targets iteratively to avoid Rust stack overflow.
fn bound<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let mut f = args.callee();
    let mut target = cx.slot(f, TARGET)?;
    let mut this = cx.slot(f, THIS)?;
    let first_args = cx.slot(f, ARGUMENTS)?;
    let mut new_target = args.new_target();
    // Fast path: single-level `.bind(this)` with no bound arguments and not constructed — zero Vec/Array alloc.
    if new_target.is_none() && cx.kind(first_args) == Kind::Undefined && cx.stands_for(target).is_none() {
        return cx.call_args_tail(target, this, &args, 0);
    }
    let mut chunks = if cx.kind(first_args) == Kind::Undefined { Vec::new() } else { vec![first_args] };
    if let Some(nt) = new_target {
        if cx.same(nt, f) {
            new_target = Some(target);
        }
    }
    while let Some(next_target) = cx.stands_for(target) {
        cx.charge(1)?;
        f = target;
        target = next_target;
        this = cx.slot(f, THIS)?;
        let chunk = cx.slot(f, ARGUMENTS)?;
        if cx.kind(chunk) != Kind::Undefined {
            chunks.push(chunk);
        }
        if let Some(nt) = new_target {
            if cx.same(nt, f) {
                new_target = Some(target);
            }
        }
    }
    let mut list = Vec::new();
    for first in chunks.into_iter().rev() {
        for i in 0..cx.array_length(first) {
            list.push(cx.get(first, Key::Index(i))?);
        }
    }
    list.extend(args.iter());
    if let Some(new_target) = new_target {
        cx.construct_through(&args, target, new_target, &list)
    } else {
        cx.call_through(&args, target, this, &list)
    }
}

/// `Function.prototype.toString`. A function in native code prints as one, under the name it was made with (a bound
/// function has none), whatever its `name` holds now; a program's function prints as its original definition.
fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let f = args.this();
    if !cx.is_callable(f) {
        return Err(cx.type_error("Function.prototype.toString requires that 'this' be a Function"));
    }
    if let Some(source) = cx.function_source(f) {
        cx.charge(crate::string::text::work(source.len()))?;
        return cx.string(source);
    }
    let Some(name) = cx.native_name(f) else { return Err(Halt::Unsupported("a function's source text")) };
    cx.string(&format!("function {name}() {{ [native code] }}"))
}
