//! `Reflect`: the internal methods of objects as functions. Each does what the function of `Object` with the same
//! name does, by the same code, but takes only an object and says whether it was done instead of throwing.
use crate::message::{complain, nearest};
use crate::object::{all_keys, from_descriptor, not_the_global, prototype_argument, set_prototype, to_descriptor};
use crate::{built, global, is_absent, list_from, members, Out};
use sg_vm::{intrinsic, Args, Attrs, Halt, Key, Kind, Local, Scope, Store};

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let reflect = cx.object()?;
    let functions = [
        built("defineProperty", 3, define_property::<S>),
        built("deleteProperty", 2, delete_property::<S>),
        built("apply", 3, apply::<S>),
        built("construct", 2, construct::<S>),
        built("get", 2, get::<S>),
        built("getOwnPropertyDescriptor", 2, get_own_property_descriptor::<S>),
        built("getPrototypeOf", 1, get_prototype_of::<S>),
        built("has", 2, has::<S>),
        built("isExtensible", 1, is_extensible::<S>),
        built("ownKeys", 1, own_keys::<S>),
        built("preventExtensions", 1, prevent_extensions::<S>),
        built("set", 3, set::<S>),
        built("setPrototypeOf", 2, set_prototype_of::<S>),
    ];
    members(&cx, reflect, &functions)?;
    cx.define(reflect, Key::TO_STRING_TAG, cx.string("Reflect")?, Attrs::CONFIGURABLE)?;
    global(&cx, "Reflect", reflect)
}

/// The first argument, which must be an object.
fn target<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>, function: &str) -> Result<Local<'s>, Halt> {
    let target = args.get(0);
    if cx.is_object(target) {
        Ok(target)
    } else {
        Err(cx.type_error(&format!("Reflect.{function} called on non-object")))
    }
}

/// Chrome's error where something that cannot be called is applied to arguments, whoever asks for it.
pub(crate) fn not_applicable<S: Store>(cx: &Scope<'_, S>, f: Local) -> Halt {
    let what = match cx.type_of(f) {
        _ if cx.kind(f) == Kind::Null => "null".to_owned(),
        "undefined" => "undefined".to_owned(),
        "object" => "an object".to_owned(),
        other => format!("a {other}"),
    };
    complain(cx, "Function.prototype.apply was called on ", f, &format!(", which is {what} and not a function"))
}

fn apply<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let f = args.get(0);
    if !cx.is_callable(f) {
        return Err(not_applicable(cx, f));
    }
    let list_val = args.get(2);
    if let Some(res) = cx.try_call_dense_array(&args, f, args.get(1), list_val) {
        return res;
    }
    let list = list_from(cx, list_val, "CreateListFromArrayLike called on non-object")?;
    cx.call_through(&args, f, args.get(1), &list)
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let f = args.get(0);
    // Called with nothing but the function, V8 finds no `newTarget` either, and refuses that.
    let new_target = if args.len() == 2 { f } else { args.get(2) };
    for each in [f, new_target] {
        if !cx.is_constructor(each) {
            return Err(complain(cx, "", each, " is not a constructor"));
        }
    }
    let list = list_from(cx, args.get(1), "CreateListFromArrayLike called on non-object")?;
    cx.construct_through(&args, f, new_target, &list)
}

fn define_property<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = target(cx, &args, "defineProperty")?;
    let key = cx.to_key(args.get(1))?;
    let property = to_descriptor(cx, args.get(2))?;
    if is_absent(cx, object, key)? {
        return Err(Halt::Unsupported("redefining a built-in that is not there yet"));
    }
    Ok(cx.boolean(cx.define_own(object, key, &property)?))
}

fn delete_property<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = target(cx, &args, "deleteProperty")?;
    let key = cx.to_key(args.get(1))?;
    Ok(cx.boolean(cx.delete(object, key)?))
}

fn get<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = target(cx, &args, "get")?;
    let key = cx.to_key(args.get(1))?;
    let receiver = if args.len() > 2 { args.get(2) } else { object };
    cx.get_as(object, key, receiver)
}

fn set<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = target(cx, &args, "set")?;
    let key = cx.to_key(args.get(1))?;
    let receiver = if args.len() > 3 { args.get(3) } else { object };
    // What stands for a built-in that is not there yet knows what assigning to it does for the object that is asked,
    // and not for another receiver.
    if !cx.same(receiver, object) {
        let marked = |found: Option<(Attrs, Local, Local)>| matches!(found, Some((attrs, getter, _)) if attrs.accessor() && cx.same(getter, cx.at(intrinsic::NOT_BUILT)));
        if marked(nearest(cx, object, key)?) || (cx.is_object(receiver) && is_absent(cx, receiver, key)?) {
            return Err(Halt::Unsupported("assigning to a built-in that is not there yet"));
        }
    }
    Ok(cx.boolean(cx.set_as(object, key, args.get(2), receiver)?))
}

fn get_own_property_descriptor<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = target(cx, &args, "getOwnPropertyDescriptor")?;
    let key = cx.to_key(args.get(1))?;
    match cx.own(object, key)? {
        Some(property) => from_descriptor(cx, property),
        None => Ok(cx.undefined()),
    }
}

fn get_prototype_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    cx.proto(target(cx, &args, "getPrototypeOf")?)
}

fn set_prototype_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = target(cx, &args, "setPrototypeOf")?;
    let proto = prototype_argument(cx, args.get(1))?;
    Ok(cx.boolean(set_prototype(cx, object, proto)?))
}

fn has<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = target(cx, &args, "has")?;
    let key = cx.to_key(args.get(1))?;
    Ok(cx.boolean(cx.has(object, key)?))
}

fn is_extensible<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(cx.is_extensible(target(cx, &args, "isExtensible")?)?))
}

fn prevent_extensions<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(cx.prevent_extensions(target(cx, &args, "preventExtensions")?)?))
}

fn own_keys<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = target(cx, &args, "ownKeys")?;
    not_the_global(cx, object)?;
    all_keys(cx, object, |_| true)
}
