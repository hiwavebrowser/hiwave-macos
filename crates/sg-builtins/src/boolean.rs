//! `Boolean` and `Boolean.prototype`.
use crate::{built, constructor, create_from, link, members, Out};
use sg_vm::{intrinsic, Args, Class, Halt, Kind, Local, Scope, Store};

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.at(intrinsic::BOOLEAN_PROTO);
    members(&cx, proto, &[built("toString", 0, to_string::<S>), built("valueOf", 0, value_of::<S>)])?;
    let boolean = constructor(&cx, "Boolean", 1, construct::<S>, proto, &[])?;
    link(&cx, proto, boolean)
}

/// Called, the argument as a boolean; with `new`, an object holding that.
fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let value = cx.boolean(cx.to_boolean(args.get(0)));
    if args.new_target().is_none() {
        return Ok(value);
    }
    let object = create_from(cx, &args, intrinsic::BOOLEAN_PROTO, Class::Boolean, 1)?;
    cx.set_slot(object, 0, value);
    Ok(object)
}

/// The boolean `this` is or holds (`ThisBooleanValue`).
fn this_boolean<S: Store>(cx: &Scope<'_, S>, this: Local, what: &str) -> Result<bool, Halt> {
    if cx.kind(this) == Kind::Bool {
        Ok(cx.to_boolean(this))
    } else if cx.is_object(this) && cx.class(this) == Class::Boolean {
        Ok(cx.to_boolean(cx.slot(this, 0)?))
    } else {
        Err(cx.type_error(&format!("Boolean.prototype.{what} called on a value that is not a boolean")))
    }
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    cx.string(if this_boolean(cx, args.this(), "toString")? { "true" } else { "false" })
}

fn value_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(this_boolean(cx, args.this(), "valueOf")?))
}
