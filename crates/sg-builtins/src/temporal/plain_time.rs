//! `Temporal.PlainTime`.
use super::duration;
use super::fields::{check_partial_object, read_partial_time, to_u16_nonneg, to_u8_nonneg};
use super::options::{
    get_difference_settings, get_options_object, get_rounding_options, get_string_opt,
    get_to_string_rounding_options, to_duration,
};
use super::{
    alloc_temporal, define_getter, get_temporal, proto_for, to_halt, value_of_throws,
    PLAIN_TIME_PROTO,
};
use crate::{built, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};
use temporal_rs::options::Overflow;
use temporal_rs::{PlainDateTime, PlainTime, ZonedDateTime};

pub(super) fn install<S: Store>(cx: &Scope<'_, S>, ns: Local) -> Result<(), Halt> {
    let proto = cx.at(PLAIN_TIME_PROTO);
    let ctor = cx.constructor("PlainTime", 0, construct::<S>)?;
    cx.define(ctor, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(cx, ctor, &[built("from", 1, from::<S>), built("compare", 2, compare::<S>)])?;
    cx.define(ns, cx.key("PlainTime")?, ctor, Attrs::HIDDEN)?;
    link(cx, proto, ctor)?;
    define_getter(cx, proto, "hour", hour::<S>)?;
    define_getter(cx, proto, "minute", minute::<S>)?;
    define_getter(cx, proto, "second", second::<S>)?;
    define_getter(cx, proto, "millisecond", millisecond::<S>)?;
    define_getter(cx, proto, "microsecond", microsecond::<S>)?;
    define_getter(cx, proto, "nanosecond", nanosecond::<S>)?;
    members(
        cx,
        proto,
        &[
            built("add", 1, add::<S>),
            built("subtract", 1, subtract::<S>),
            built("with", 1, with::<S>),
            built("until", 1, until::<S>),
            built("since", 1, since::<S>),
            built("round", 1, round::<S>),
            built("equals", 1, equals::<S>),
            built("toString", 0, to_string::<S>),
            built("toLocaleString", 0, to_locale_string::<S>),
            built("toJSON", 0, to_json::<S>),
            built("valueOf", 0, value_of_throws::<S>),
        ],
    )?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Temporal.PlainTime")?, Attrs::CONFIGURABLE)
}

pub(crate) fn wrap<'s, S: Store>(cx: &'s Scope<'_, S>, pt: PlainTime) -> Out<'s> {
    alloc_temporal(cx, cx.at(PLAIN_TIME_PROTO), Class::TemporalPlainTime, pt)
}

fn unwrap<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<PlainTime, Halt> {
    get_temporal(cx, val, Class::TemporalPlainTime, "Temporal.PlainTime")
}

pub(crate) fn to_plain_time<S: Store>(
    cx: &Scope<'_, S>,
    val: Local,
    opts_val: Local,
) -> Result<PlainTime, Halt> {
    if cx.is_object(val) {
        match cx.class(val) {
            Class::TemporalPlainTime => {
                let pt = unwrap(cx, val)?;
                let opts = get_options_object(cx, opts_val)?;
                let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
                return Ok(pt);
            }
            Class::TemporalPlainDateTime => {
                let pt = get_temporal::<S, PlainDateTime>(cx, val, Class::TemporalPlainDateTime, "Temporal.PlainDateTime")?.to_plain_time();
                let opts = get_options_object(cx, opts_val)?;
                let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
                return Ok(pt);
            }
            Class::TemporalZonedDateTime => {
                let pt = get_temporal::<S, ZonedDateTime>(cx, val, Class::TemporalZonedDateTime, "Temporal.ZonedDateTime")?.to_plain_time();
                let opts = get_options_object(cx, opts_val)?;
                let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
                return Ok(pt);
            }
            _ => {
                let partial = read_partial_time(cx, val)?;
                if partial.is_empty() {
                    return Err(cx.type_error("PlainTime object must define at least one time field"));
                }
                let opts = get_options_object(cx, opts_val)?;
                let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
                return PlainTime::from_partial(partial, overflow).map_err(|e| to_halt(cx, e));
            }
        }
    }
    if cx.is_string(val) {
        let s = String::from_utf16(&cx.units(val)).map_err(|_| cx.range_error("Invalid time string"))?;
        let pt = PlainTime::from_utf8(s.as_bytes()).map_err(|e| to_halt(cx, e))?;
        let opts = get_options_object(cx, opts_val)?;
        let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
        return Ok(pt);
    }
    Err(cx.type_error("PlainTime must be a string or object"))
}

fn opt_u8<S: Store>(cx: &Scope<'_, S>, val: Local, name: &str) -> Result<u8, Halt> {
    if cx.is_undefined(val) { Ok(0) } else { to_u8_nonneg(cx, val, name) }
}
fn opt_u16<S: Store>(cx: &Scope<'_, S>, val: Local, name: &str) -> Result<u16, Halt> {
    if cx.is_undefined(val) { Ok(0) } else { to_u16_nonneg(cx, val, name) }
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor Temporal.PlainTime requires 'new'"));
    }
    let h = opt_u8(cx, args.get(0), "hour")?;
    let mi = opt_u8(cx, args.get(1), "minute")?;
    let s = opt_u8(cx, args.get(2), "second")?;
    let ms = opt_u16(cx, args.get(3), "millisecond")?;
    let us = opt_u16(cx, args.get(4), "microsecond")?;
    let ns = opt_u16(cx, args.get(5), "nanosecond")?;
    let pt = PlainTime::try_new(h, mi, s, ms, us, ns).map_err(|e| to_halt(cx, e))?;
    let proto = proto_for(cx, &args, PLAIN_TIME_PROTO)?;
    alloc_temporal(cx, proto, Class::TemporalPlainTime, pt)
}

fn from<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    wrap(cx, to_plain_time(cx, args.get(0), args.get(1))?)
}

fn compare<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let one = to_plain_time(cx, args.get(0), cx.undefined())?;
    let two = to_plain_time(cx, args.get(1), cx.undefined())?;
    Ok(cx.int(one.cmp(&two) as i32))
}

fn hour<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.hour()))) }
fn minute<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.minute()))) }
fn second<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.second()))) }
fn millisecond<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.millisecond()))) }
fn microsecond<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.microsecond()))) }
fn nanosecond<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.nanosecond()))) }

fn add<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pt = unwrap(cx, args.this())?;
    let dur = to_duration(cx, args.get(0))?;
    wrap(cx, pt.add(&dur).map_err(|e| to_halt(cx, e))?)
}

fn subtract<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pt = unwrap(cx, args.this())?;
    let dur = to_duration(cx, args.get(0))?;
    wrap(cx, pt.subtract(&dur).map_err(|e| to_halt(cx, e))?)
}

fn with<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pt = unwrap(cx, args.this())?;
    let like = args.get(0);
    check_partial_object(cx, like)?;
    let partial = read_partial_time(cx, like)?;
    let opts = get_options_object(cx, args.get(1))?;
    let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
    wrap(cx, pt.with(partial, overflow).map_err(|e| to_halt(cx, e))?)
}

fn until<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pt = unwrap(cx, args.this())?;
    let other = to_plain_time(cx, args.get(0), cx.undefined())?;
    let settings = get_difference_settings(cx, args.get(1))?;
    duration::wrap(cx, pt.until(&other, settings).map_err(|e| to_halt(cx, e))?)
}

fn since<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pt = unwrap(cx, args.this())?;
    let other = to_plain_time(cx, args.get(0), cx.undefined())?;
    let settings = get_difference_settings(cx, args.get(1))?;
    duration::wrap(cx, pt.since(&other, settings).map_err(|e| to_halt(cx, e))?)
}

fn round<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pt = unwrap(cx, args.this())?;
    let (opts, _) = get_rounding_options(cx, args.get(0), false)?;
    wrap(cx, pt.round(opts).map_err(|e| to_halt(cx, e))?)
}

fn equals<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pt = unwrap(cx, args.this())?;
    let other = to_plain_time(cx, args.get(0), cx.undefined())?;
    Ok(cx.boolean(pt == other))
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pt = unwrap(cx, args.this())?;
    let opts = get_options_object(cx, args.get(0))?;
    let rounding = get_to_string_rounding_options(cx, opts)?;
    cx.string(&pt.to_ixdtf_string(rounding).map_err(|e| to_halt(cx, e))?)
}

fn to_json<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pt = unwrap(cx, args.this())?;
    cx.string(&pt.to_ixdtf_string(Default::default()).map_err(|e| to_halt(cx, e))?)
}

fn to_locale_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pt = unwrap(cx, args.this())?;
    let ms = (pt.epoch_ns_for_utc().0 / 1_000_000) as i64;
    crate::intl::date_time_format::temporal_to_locale(
        cx,
        ms,
        crate::intl::date_time_format::TemporalKind::PlainTime,
        None,
        args.get(0),
        args.get(1),
    )
}
