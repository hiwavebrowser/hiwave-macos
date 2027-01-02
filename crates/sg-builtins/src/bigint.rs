//! `BigInt`, its two functions, and its prototype. The arithmetic is in `sg-bigint` and the operators in `sg-vm`.
use crate::message::{tell, Part};
use crate::{built, constructor, intl, link, members, Out};
use sg_bigint::{BigInt, Error};
use sg_vm::{intrinsic, Args, Attrs, Class, ErrorKind, Halt, Hint, Key, Kind, Local, Scope, Store};

/// The largest index: `ToIndex` refuses what is above.
const MAX_INDEX: f64 = 9_007_199_254_740_991.0;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.at(intrinsic::BIGINT_PROTO);
    let statics = [built("asUintN", 2, as_uint_n::<S>), built("asIntN", 2, as_int_n::<S>)];
    let bigint = constructor(&cx, "BigInt", 1, construct::<S>, proto, &statics)?;
    link(&cx, proto, bigint)?;
    let methods = [
        built("toLocaleString", 0, to_locale_string::<S>),
        built("toString", 0, to_string::<S>),
        built("valueOf", 0, value_of::<S>),
    ];
    members(&cx, proto, &methods)?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("BigInt")?, Attrs::CONFIGURABLE)
}

/// `BigInt(value)`: unlike everywhere else a number is taken too, if it is an integer.
fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_some() {
        return Err(cx.type_error("BigInt is not a constructor"));
    }
    let value = cx.to_primitive(args.get(0), Hint::Number)?;
    if !matches!(cx.kind(value), Kind::Int32 | Kind::Double) {
        return to_bigint(cx, value);
    }
    match sg_bigint::from_f64(cx.to_number(value)?) {
        Err(Error::NotAnInteger) => {
            let parts = [Part::Text("The number "), Part::Value(value), Part::Text(" cannot be converted to a BigInt because it is not an integer")];
            Err(tell(cx, ErrorKind::Range, &parts))
        }
        result => cx.bigint(result),
    }
}

/// `ToBigInt`.
pub(crate) fn to_bigint<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local<'s>) -> Out<'s> {
    let value = cx.to_primitive(value, Hint::Number)?;
    let kind = match cx.kind(value) {
        Kind::BigInt => return Ok(value),
        Kind::Bool => return cx.bigint(Ok(BigInt::from(u64::from(cx.to_boolean(value))))),
        Kind::String => match cx.parse_bigint(value)? {
            Some(result) => return cx.bigint(Ok(result)),
            None => ErrorKind::Syntax,
        },
        _ => ErrorKind::Type,
    };
    Err(tell(cx, kind, &[Part::Text("Cannot convert "), Part::Value(value), Part::Text(" to a BigInt")]))
}

/// The arguments of `asIntN` and `asUintN`: `ToIndex` of the first, then the second as a BigInt.
fn bits_and_value<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>) -> Result<(u64, Local<'s>), Halt> {
    let bits = cx.to_integer(args.get(0))?;
    if !(0.0..=MAX_INDEX).contains(&bits) {
        return Err(cx.range_error("Invalid value: not (convertible to) a safe integer"));
    }
    Ok((bits as u64, to_bigint(cx, args.get(1))?))
}

fn as_int_n<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (bits, value) = bits_and_value(cx, &args)?;
    cx.bigint(cx.with_bigint(value, |x, meter| sg_bigint::as_int_n(bits, x, meter)))
}

fn as_uint_n<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (bits, value) = bits_and_value(cx, &args)?;
    cx.bigint(cx.with_bigint(value, |x, meter| sg_bigint::as_uint_n(bits, x, meter)))
}

/// The BigInt `this` is or holds (`ThisBigIntValue`).
fn this_bigint<'s, S: Store>(cx: &'s Scope<'_, S>, this: Local<'s>, what: &str) -> Out<'s> {
    if cx.kind(this) == Kind::BigInt {
        Ok(this)
    } else if cx.is_object(this) && cx.class(this) == Class::BigInt {
        cx.slot(this, 0)
    } else {
        Err(cx.type_error(&format!("BigInt.prototype.{what} requires that 'this' be a BigInt")))
    }
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let value = this_bigint(cx, args.this(), "toString")?;
    let radix = if cx.is_undefined(args.get(0)) { 10.0 } else { cx.to_integer(args.get(0))? };
    // Past the end a cast stops at the largest or smallest number, which is no radix either.
    match cx.with_bigint(value, |x, meter| sg_bigint::to_string(x, radix as u32, meter)) {
        Ok(text) => cx.string(&text),
        Err(e) => Err(cx.bigint_error(e)),
    }
}

fn value_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    this_bigint(cx, args.this(), "valueOf")
}

fn to_locale_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let value = this_bigint(cx, args.this(), "toLocaleString")?;
    intl::number_format::to_locale_string(cx, value, &args, "BigInt.prototype.toLocaleString")
}
