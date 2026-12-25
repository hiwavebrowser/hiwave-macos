//! `Error`, the other error constructors, and `Error.prototype`.
use crate::{built, constructor, kept, lacking, link, members, Out};
use sg_vm::{intrinsic, names, Args, Attrs, Class, ErrorKind, Halt, NativeFn, Scope, Store};

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let constructors: [NativeFn<S>; 7] = [
        construct::<0, S>,
        construct::<1, S>,
        construct::<2, S>,
        construct::<3, S>,
        construct::<4, S>,
        construct::<5, S>,
        construct::<6, S>,
    ];
    for (i, kind) in ErrorKind::ALL.into_iter().enumerate() {
        let each = cx.child();
        let proto = each.at(intrinsic::ERROR_PROTO + i);
        // `captureStackTrace` and `stackTraceLimit` are V8's own, and go with the `stack` it gives every error.
        let statics = if i == 0 { vec![lacking("captureStackTrace"), built("isError", 1, is_error::<S>), lacking("stackTraceLimit")] } else { Vec::new() };
        let f = constructor(&each, kind.name(), 1, constructors[i], proto, &statics)?;
        each.keep(kept::ERROR + i, f);
        // The realm gave the prototype its `name` and `message` before there was a constructor to come first.
        link(&each, proto, f)?;
        each.move_last(proto, names::NAME)?;
        each.move_last(proto, names::MESSAGE)?;
        if i == 0 {
            members(&each, proto, &[built("toString", 0, to_string::<S>)])?;
            each.keep(kept::ERROR_TO_STRING, each.get(proto, names::TO_STRING)?);
        } else {
            // The other constructors inherit from `Error` itself.
            each.set_proto(f, each.at(kept::ERROR));
        }
    }
    Ok(())
}

/// `Error.isError`: whether the value was made by an error constructor, whatever its prototype is now.
fn is_error<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let value = args.get(0);
    Ok(cx.boolean(cx.is_object(value) && cx.class(value) == Class::Error))
}

/// The constructor of kind `KIND` in `ErrorKind::ALL`, called with or without `new`.
fn construct<'s, const KIND: usize, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    // The prototype is the `prototype` of what `new` was applied to when that is an object, and this kind's own
    // otherwise (`OrdinaryCreateFromConstructor`).
    let mut proto = cx.at(intrinsic::ERROR_PROTO + KIND);
    if let Some(target) = args.new_target() {
        let own = cx.get(target, names::PROTOTYPE)?;
        if cx.is_object(own) {
            proto = own;
        }
    }
    let error = cx.error_object(proto)?;
    let message = args.get(0);
    if !cx.is_undefined(message) {
        let message = cx.to_string(message)?;
        cx.define(error, names::MESSAGE, message, Attrs::HIDDEN)?;
    }
    let options = args.get(1);
    if cx.is_object(options) && cx.has(options, names::CAUSE)? {
        let cause = cx.get(options, names::CAUSE)?;
        cx.define(error, names::CAUSE, cause, Attrs::HIDDEN)?;
    }
    Ok(error)
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let error = args.this();
    if !cx.is_object(error) {
        return Err(cx.type_error("Error.prototype.toString called on a value that is not an object"));
    }
    let name = cx.get(error, names::NAME)?;
    let name = if cx.is_undefined(name) { "Error".encode_utf16().collect() } else { cx.to_units(name)? };
    let message = cx.get(error, names::MESSAGE)?;
    let message = if cx.is_undefined(message) { Vec::new() } else { cx.to_units(message)? };
    let text = if name.is_empty() {
        message
    } else if message.is_empty() {
        name
    } else {
        let mut text = name;
        text.extend(": ".encode_utf16());
        text.extend(message);
        text
    };
    cx.string_units(&text)
}
