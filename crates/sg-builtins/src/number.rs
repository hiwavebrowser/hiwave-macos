//! `Number` and its prototype.
use crate::{built, constructor, create_from, intl, link, members, Out};
use sg_vm::{intrinsic, Args, Attrs, Class, Halt, Kind, Local, Scope, Store};

mod digits;
pub(crate) mod radix;

/// The largest whole number below which every whole number is a double.
const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.at(intrinsic::NUMBER_PROTO);
    let statics = [
        built("isFinite", 1, is_finite::<S>),
        built("isInteger", 1, is_integer::<S>),
        built("isNaN", 1, is_nan::<S>),
        built("isSafeInteger", 1, is_safe_integer::<S>),
    ];
    let number = constructor(&cx, "Number", 1, construct::<S>, proto, &statics)?;
    // The same functions as the globals of these names.
    for name in ["parseFloat", "parseInt"] {
        let each = cx.child();
        let key = each.key(name)?;
        each.define(number, key, each.get(each.at(intrinsic::GLOBAL), key)?, Attrs::HIDDEN)?;
    }
    for (name, value) in [
        ("MAX_VALUE", f64::MAX),
        ("MIN_VALUE", f64::from_bits(1)),
        ("NaN", f64::NAN),
        ("NEGATIVE_INFINITY", f64::NEG_INFINITY),
        ("POSITIVE_INFINITY", f64::INFINITY),
        ("MAX_SAFE_INTEGER", MAX_SAFE),
        ("MIN_SAFE_INTEGER", -MAX_SAFE),
        ("EPSILON", f64::EPSILON),
    ] {
        cx.define(number, cx.key(name)?, cx.number(value), Attrs::NONE)?;
    }
    link(&cx, proto, number)?;
    let methods = [
        built("toExponential", 1, to_exponential::<S>),
        built("toFixed", 1, to_fixed::<S>),
        built("toPrecision", 1, to_precision::<S>),
        built("toString", 1, to_string::<S>),
        built("valueOf", 0, value_of::<S>),
        built("toLocaleString", 0, to_locale_string::<S>),
    ];
    members(&cx, proto, &methods)
}

/// Called, the argument as a number; with `new`, an object holding that.
fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let value = if args.is_empty() { cx.int(0) } else { cx.to_numeric(args.get(0))? };
    // Here alone a BigInt becomes a number.
    let value = if cx.kind(value) == Kind::BigInt { cx.number(cx.with_bigint(value, |x, _| sg_bigint::to_f64(x))) } else { value };
    if args.new_target().is_none() {
        return Ok(value);
    }
    let object = create_from(cx, &args, intrinsic::NUMBER_PROTO, Class::Number, 1)?;
    cx.set_slot(object, 0, value);
    Ok(object)
}

/// The argument when it is a number; these functions convert nothing.
fn given<S: Store>(cx: &Scope<'_, S>, args: &Args) -> Result<Option<f64>, Halt> {
    let value = args.get(0);
    Ok(if matches!(cx.kind(value), Kind::Int32 | Kind::Double) { Some(cx.to_number(value)?) } else { None })
}

fn is_finite<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(given(cx, &args)?.is_some_and(f64::is_finite)))
}

fn is_integer<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(given(cx, &args)?.is_some_and(|x| x.is_finite() && x.trunc() == x)))
}

fn is_nan<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(given(cx, &args)?.is_some_and(f64::is_nan)))
}

fn is_safe_integer<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(given(cx, &args)?.is_some_and(|x| x.trunc() == x && x.abs() <= MAX_SAFE)))
}

/// The number `this` is or holds (`ThisNumberValue`).
fn this_number<S: Store>(cx: &Scope<'_, S>, this: Local, what: &str) -> Result<f64, Halt> {
    if matches!(cx.kind(this), Kind::Int32 | Kind::Double) {
        cx.to_number(this)
    } else if cx.is_object(this) && cx.class(this) == Class::Number {
        cx.to_number(cx.slot(this, 0)?)
    } else {
        Err(cx.type_error(&format!("Number.prototype.{what} requires that 'this' be a Number")))
    }
}

/// `x`'s text with a minus sign before it when `x` is below zero, which negative zero is not.
fn signed<'s, S: Store>(cx: &'s Scope<'_, S>, x: f64, text: impl FnOnce(f64) -> String) -> Out<'s> {
    let digits = text(x.abs());
    if x < 0.0 {
        cx.string(&format!("-{digits}"))
    } else {
        cx.string(&digits)
    }
}

/// `x` as the language writes a number without being told how.
fn plain<'s, S: Store>(cx: &'s Scope<'_, S>, x: f64) -> Out<'s> {
    cx.to_string(cx.number(x))
}

fn to_exponential<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let x = this_number(cx, args.this(), "toExponential")?;
    let places = cx.to_integer(args.get(0))?;
    if !x.is_finite() {
        return plain(cx, x);
    }
    if !(0.0..=100.0).contains(&places) {
        return Err(cx.range_error("toExponential() argument must be between 0 and 100"));
    }
    let places = (!cx.is_undefined(args.get(0))).then_some(places as u32);
    signed(cx, x, |x| digits::exponential(x, places))
}

fn to_fixed<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let x = this_number(cx, args.this(), "toFixed")?;
    let places = cx.to_integer(args.get(0))?;
    if !(0.0..=100.0).contains(&places) {
        return Err(cx.range_error("toFixed() digits argument must be between 0 and 100"));
    }
    if !x.is_finite() || x.abs() >= 1e21 {
        return plain(cx, x);
    }
    signed(cx, x, |x| digits::fixed(x, places as u32))
}

fn to_precision<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let x = this_number(cx, args.this(), "toPrecision")?;
    if cx.is_undefined(args.get(0)) {
        return plain(cx, x);
    }
    let count = cx.to_integer(args.get(0))?;
    if !x.is_finite() {
        return plain(cx, x);
    }
    if !(1.0..=100.0).contains(&count) {
        return Err(cx.range_error("toPrecision() argument must be between 1 and 100"));
    }
    signed(cx, x, |x| digits::precision(x, count as u32))
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let x = this_number(cx, args.this(), "toString")?;
    let radix = if cx.is_undefined(args.get(0)) { 10.0 } else { cx.to_integer(args.get(0))? };
    if !(2.0..=36.0).contains(&radix) {
        return Err(cx.range_error("toString() radix argument must be between 2 and 36"));
    }
    if radix == 10.0 || !x.is_finite() {
        return plain(cx, x);
    }
    signed(cx, x, |x| radix::to_text(x, radix as u32))
}

fn value_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.number(this_number(cx, args.this(), "valueOf")?))
}

fn to_locale_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let x = this_number(cx, args.this(), "toLocaleString")?;
    intl::number_format::to_locale_string(cx, cx.number(x), &args, "Number.prototype.toLocaleString")
}
