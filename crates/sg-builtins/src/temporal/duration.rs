//! `Temporal.Duration`.
use super::options::{
    get_options_object, get_relative_to, get_rounding_options, get_string_opt,
    get_to_string_rounding_options, to_duration, to_i128_if_integral, to_i64_if_integral,
    to_partial_duration,
};
use super::{
    alloc_temporal, define_getter, get_temporal, proto_for, to_halt, tz_provider, value_of_throws,
    DURATION_PROTO,
};
use crate::{built, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};
use std::str::FromStr;
use temporal_rs::options::Unit;
use temporal_rs::Duration;

pub(super) fn install<S: Store>(cx: &Scope<'_, S>, ns: Local) -> Result<(), Halt> {
    let proto = cx.object()?;
    cx.keep(DURATION_PROTO, proto);
    let ctor = cx.constructor("Duration", 0, construct::<S>)?;
    cx.define(ctor, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(cx, ctor, &[built("from", 1, from::<S>), built("compare", 2, compare::<S>)])?;
    cx.define(ns, cx.key("Duration")?, ctor, Attrs::HIDDEN)?;
    link(cx, proto, ctor)?;
    define_getter(cx, proto, "years", get_years::<S>)?;
    define_getter(cx, proto, "months", get_months::<S>)?;
    define_getter(cx, proto, "weeks", get_weeks::<S>)?;
    define_getter(cx, proto, "days", get_days::<S>)?;
    define_getter(cx, proto, "hours", get_hours::<S>)?;
    define_getter(cx, proto, "minutes", get_minutes::<S>)?;
    define_getter(cx, proto, "seconds", get_seconds::<S>)?;
    define_getter(cx, proto, "milliseconds", get_milliseconds::<S>)?;
    define_getter(cx, proto, "microseconds", get_microseconds::<S>)?;
    define_getter(cx, proto, "nanoseconds", get_nanoseconds::<S>)?;
    define_getter(cx, proto, "sign", get_sign::<S>)?;
    define_getter(cx, proto, "blank", get_blank::<S>)?;
    members(
        cx,
        proto,
        &[
            built("with", 1, with::<S>),
            built("negated", 0, negated::<S>),
            built("abs", 0, abs::<S>),
            built("add", 1, add::<S>),
            built("subtract", 1, subtract::<S>),
            built("round", 1, round::<S>),
            built("total", 1, total::<S>),
            built("toJSON", 0, to_json::<S>),
            built("toString", 0, to_string::<S>),
            built("toLocaleString", 0, to_locale_string::<S>),
            built("valueOf", 0, value_of_throws::<S>),
        ],
    )?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Temporal.Duration")?, Attrs::CONFIGURABLE)
}

pub(crate) fn wrap<'s, S: Store>(cx: &'s Scope<'_, S>, dur: Duration) -> Out<'s> {
    alloc_temporal(cx, cx.at(DURATION_PROTO), Class::TemporalDuration, dur)
}

fn unwrap<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<Duration, Halt> {
    get_temporal(cx, val, Class::TemporalDuration, "Temporal.Duration")
}

fn opt_i64<S: Store>(cx: &Scope<'_, S>, val: Local, name: &str) -> Result<i64, Halt> {
    if cx.is_undefined(val) { Ok(0) } else { to_i64_if_integral(cx, val, name) }
}

fn opt_i128<S: Store>(cx: &Scope<'_, S>, val: Local, name: &str) -> Result<i128, Halt> {
    if cx.is_undefined(val) { Ok(0) } else { to_i128_if_integral(cx, val, name) }
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor Temporal.Duration requires 'new'"));
    }
    let y = opt_i64(cx, args.get(0), "years")?;
    let mo = opt_i64(cx, args.get(1), "months")?;
    let w = opt_i64(cx, args.get(2), "weeks")?;
    let d = opt_i64(cx, args.get(3), "days")?;
    let h = opt_i64(cx, args.get(4), "hours")?;
    let mi = opt_i64(cx, args.get(5), "minutes")?;
    let s = opt_i64(cx, args.get(6), "seconds")?;
    let ms = opt_i64(cx, args.get(7), "milliseconds")?;
    let us = opt_i128(cx, args.get(8), "microseconds")?;
    let ns = opt_i128(cx, args.get(9), "nanoseconds")?;
    let dur = Duration::new(y, mo, w, d, h, mi, s, ms, us, ns).map_err(|e| to_halt(cx, e))?;
    let proto = proto_for(cx, &args, DURATION_PROTO)?;
    alloc_temporal(cx, proto, Class::TemporalDuration, dur)
}

fn from<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let dur = to_duration(cx, args.get(0))?;
    wrap(cx, dur)
}

fn compare<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let one = to_duration(cx, args.get(0))?;
    let two = to_duration(cx, args.get(1))?;
    let opts = get_options_object(cx, args.get(2))?;
    let rel = get_relative_to(cx, opts)?;
    let provider = tz_provider();
    let ord = one.compare_with_provider(&two, rel, &provider).map_err(|e| to_halt(cx, e))?;
    Ok(cx.int(ord as i32))
}

fn get_years<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.number(unwrap(cx, args.this())?.years() as f64)) }
fn get_months<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.number(unwrap(cx, args.this())?.months() as f64)) }
fn get_weeks<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.number(unwrap(cx, args.this())?.weeks() as f64)) }
fn get_days<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.number(unwrap(cx, args.this())?.days() as f64)) }
fn get_hours<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.number(unwrap(cx, args.this())?.hours() as f64)) }
fn get_minutes<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.number(unwrap(cx, args.this())?.minutes() as f64)) }
fn get_seconds<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.number(unwrap(cx, args.this())?.seconds() as f64)) }
fn get_milliseconds<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.number(unwrap(cx, args.this())?.milliseconds() as f64)) }
fn get_microseconds<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.number(unwrap(cx, args.this())?.microseconds() as f64)) }
fn get_nanoseconds<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.number(unwrap(cx, args.this())?.nanoseconds() as f64)) }
fn get_sign<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = match unwrap(cx, args.this())?.sign() {
        temporal_rs::Sign::Negative => -1,
        temporal_rs::Sign::Zero => 0,
        temporal_rs::Sign::Positive => 1,
    };
    Ok(cx.int(s))
}
fn get_blank<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.boolean(unwrap(cx, args.this())?.is_zero())) }

fn with<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let dur = unwrap(cx, args.this())?;
    let arg = args.get(0);
    if !cx.is_object(arg) {
        return Err(cx.type_error("Duration.prototype.with requires an object"));
    }
    let p = to_partial_duration(cx, arg)?;
    let next = Duration::new(
        p.years.unwrap_or(dur.years()),
        p.months.unwrap_or(dur.months()),
        p.weeks.unwrap_or(dur.weeks()),
        p.days.unwrap_or(dur.days()),
        p.hours.unwrap_or(dur.hours()),
        p.minutes.unwrap_or(dur.minutes()),
        p.seconds.unwrap_or(dur.seconds()),
        p.milliseconds.unwrap_or(dur.milliseconds()),
        p.microseconds.unwrap_or(dur.microseconds()),
        p.nanoseconds.unwrap_or(dur.nanoseconds()),
    )
    .map_err(|e| to_halt(cx, e))?;
    wrap(cx, next)
}

fn negated<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    wrap(cx, unwrap(cx, args.this())?.negated())
}

fn abs<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    wrap(cx, unwrap(cx, args.this())?.abs())
}

fn add<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let dur = unwrap(cx, args.this())?;
    let other = to_duration(cx, args.get(0))?;
    let next = dur.add(&other).map_err(|e| to_halt(cx, e))?;
    wrap(cx, next)
}

fn subtract<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let dur = unwrap(cx, args.this())?;
    let other = to_duration(cx, args.get(0))?;
    let next = dur.subtract(&other).map_err(|e| to_halt(cx, e))?;
    wrap(cx, next)
}

fn round<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let dur = unwrap(cx, args.this())?;
    let (opts, rel) = get_rounding_options(cx, args.get(0), true)?;
    let provider = tz_provider();
    let next = dur.round_with_provider(opts, rel, &provider).map_err(|e| to_halt(cx, e))?;
    wrap(cx, next)
}

fn total<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let dur = unwrap(cx, args.this())?;
    let arg = args.get(0);
    if cx.is_undefined(arg) {
        return Err(cx.type_error("totalOf argument is required"));
    }
    let (unit, rel) = if cx.is_string(arg) {
        let s = String::from_utf16(&cx.units(arg)).map_err(|_| cx.range_error("Invalid unit"))?;
        let u = Unit::from_str(&s).map_err(|_| cx.range_error("Invalid unit"))?;
        (u, None)
    } else {
        let opts = get_options_object(cx, arg)?;
        let rel = get_relative_to(cx, opts)?;
        let u = get_string_opt::<S, Unit>(cx, opts, "unit")?
            .ok_or_else(|| cx.range_error("unit option is required"))?;
        (u, rel)
    };
    let provider = tz_provider();
    let res = dur.total_with_provider(unit, rel, &provider).map_err(|e| to_halt(cx, e))?;
    Ok(cx.number(res.as_inner()))
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let dur = unwrap(cx, args.this())?;
    let opts = get_options_object(cx, args.get(0))?;
    let rounding = get_to_string_rounding_options(cx, opts)?;
    let text = dur.as_temporal_string(rounding).map_err(|e| to_halt(cx, e))?;
    cx.string(&text)
}

fn to_json<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let dur = unwrap(cx, args.this())?;
    let text = dur.as_temporal_string(Default::default()).map_err(|e| to_halt(cx, e))?;
    cx.string(&text)
}

fn to_locale_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let dur = unwrap(cx, args.this())?;
    let text = dur.as_temporal_string(Default::default()).map_err(|e| to_halt(cx, e))?;
    cx.string(&text)
}
