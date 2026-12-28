//! `Temporal.Instant` and `Date.prototype.toTemporalInstant`.
use super::options::{
    get_difference_settings, get_options_object, get_rounding_options,
    get_to_string_rounding_options, parse_time_zone, to_duration, to_i64_if_integral,
};
use super::{
    alloc_temporal, bigint_to_i128, define_getter, get_temporal, i128_to_bigint, proto_for,
    to_halt, tz_provider, value_of_throws, DURATION_PROTO, INSTANT_PROTO, ZONED_DATE_TIME_PROTO,
};
use crate::{built, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};
use temporal_rs::Instant;

pub(super) fn install<S: Store>(cx: &Scope<'_, S>, ns: Local) -> Result<(), Halt> {
    let proto = cx.object()?;
    cx.keep(INSTANT_PROTO, proto);
    let ctor = cx.constructor("Instant", 1, construct::<S>)?;
    cx.define(ctor, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(
        cx,
        ctor,
        &[
            built("from", 1, from::<S>),
            built("fromEpochMilliseconds", 1, from_epoch_ms::<S>),
            built("fromEpochNanoseconds", 1, from_epoch_ns::<S>),
            built("compare", 2, compare::<S>),
        ],
    )?;
    cx.define(ns, cx.key("Instant")?, ctor, Attrs::HIDDEN)?;
    link(cx, proto, ctor)?;
    define_getter(cx, proto, "epochMilliseconds", epoch_ms::<S>)?;
    define_getter(cx, proto, "epochNanoseconds", epoch_ns::<S>)?;
    members(
        cx,
        proto,
        &[
            built("add", 1, add::<S>),
            built("subtract", 1, subtract::<S>),
            built("until", 1, until::<S>),
            built("since", 1, since::<S>),
            built("round", 1, round::<S>),
            built("equals", 1, equals::<S>),
            built("toString", 0, to_string::<S>),
            built("toLocaleString", 0, to_locale_string::<S>),
            built("toJSON", 0, to_json::<S>),
            built("valueOf", 0, value_of_throws::<S>),
            built("toZonedDateTimeISO", 1, to_zoned_date_time_iso::<S>),
        ],
    )?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Temporal.Instant")?, Attrs::CONFIGURABLE)
}

pub(crate) fn wrap<'s, S: Store>(cx: &'s Scope<'_, S>, instant: Instant) -> Out<'s> {
    alloc_temporal(cx, cx.at(INSTANT_PROTO), Class::TemporalInstant, instant)
}

pub(crate) fn from_date_ms<'s, S: Store>(cx: &'s Scope<'_, S>, time: f64) -> Out<'s> {
    if !time.is_finite() {
        return Err(cx.range_error("Invalid time value"));
    }
    let inst = Instant::from_epoch_milliseconds(time.trunc() as i64).map_err(|e| to_halt(cx, e))?;
    wrap(cx, inst)
}

fn unwrap<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<Instant, Halt> {
    get_temporal(cx, val, Class::TemporalInstant, "Temporal.Instant")
}

pub(crate) fn to_instant<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<Instant, Halt> {
    if cx.is_object(val) && cx.class(val) == Class::TemporalInstant {
        return unwrap(cx, val);
    }
    if cx.is_object(val) && cx.class(val) == Class::TemporalZonedDateTime {
        let zdt: temporal_rs::ZonedDateTime =
            get_temporal(cx, val, Class::TemporalZonedDateTime, "Temporal.ZonedDateTime")?;
        return Ok(zdt.to_instant());
    }
    if !cx.is_string(val) && !cx.is_object(val) {
        return Err(cx.type_error("Instant must be a string, Temporal.Instant, or Temporal.ZonedDateTime"));
    }
    let units = cx.to_units(val)?;
    let text = String::from_utf16(&units).map_err(|_| cx.range_error("Invalid instant string"))?;
    Instant::from_utf8(text.as_bytes()).map_err(|e| to_halt(cx, e))
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor Temporal.Instant requires 'new'"));
    }
    let ns = bigint_to_i128(cx, args.get(0))?;
    let inst = Instant::try_new(ns).map_err(|e| to_halt(cx, e))?;
    let proto = proto_for(cx, &args, INSTANT_PROTO)?;
    alloc_temporal(cx, proto, Class::TemporalInstant, inst)
}

fn from<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let inst = to_instant(cx, args.get(0))?;
    wrap(cx, inst)
}

fn from_epoch_ms<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let ms = to_i64_if_integral(cx, args.get(0), "epochMilliseconds")?;
    let inst = Instant::from_epoch_milliseconds(ms).map_err(|e| to_halt(cx, e))?;
    wrap(cx, inst)
}

fn from_epoch_ns<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let ns = bigint_to_i128(cx, args.get(0))?;
    let inst = Instant::try_new(ns).map_err(|e| to_halt(cx, e))?;
    wrap(cx, inst)
}

fn compare<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let one = to_instant(cx, args.get(0))?;
    let two = to_instant(cx, args.get(1))?;
    Ok(cx.int(one.as_i128().cmp(&two.as_i128()) as i32))
}

fn epoch_ms<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let inst = unwrap(cx, args.this())?;
    Ok(cx.number(inst.epoch_milliseconds() as f64))
}

fn epoch_ns<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let inst = unwrap(cx, args.this())?;
    i128_to_bigint(cx, inst.as_i128())
}

fn add<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let inst = unwrap(cx, args.this())?;
    let dur = to_duration(cx, args.get(0))?;
    let next = inst.add(&dur).map_err(|e| to_halt(cx, e))?;
    wrap(cx, next)
}

fn subtract<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let inst = unwrap(cx, args.this())?;
    let dur = to_duration(cx, args.get(0))?;
    let next = inst.subtract(&dur).map_err(|e| to_halt(cx, e))?;
    wrap(cx, next)
}

fn until<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let inst = unwrap(cx, args.this())?;
    let other = to_instant(cx, args.get(0))?;
    let settings = get_difference_settings(cx, args.get(1))?;
    let dur = inst.until(&other, settings).map_err(|e| to_halt(cx, e))?;
    alloc_temporal(cx, cx.at(DURATION_PROTO), Class::TemporalDuration, dur)
}

fn since<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let inst = unwrap(cx, args.this())?;
    let other = to_instant(cx, args.get(0))?;
    let settings = get_difference_settings(cx, args.get(1))?;
    let dur = inst.since(&other, settings).map_err(|e| to_halt(cx, e))?;
    alloc_temporal(cx, cx.at(DURATION_PROTO), Class::TemporalDuration, dur)
}

fn round<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let inst = unwrap(cx, args.this())?;
    let (opts, _) = get_rounding_options(cx, args.get(0), false)?;
    let next = inst.round(opts).map_err(|e| to_halt(cx, e))?;
    wrap(cx, next)
}

fn equals<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let inst = unwrap(cx, args.this())?;
    let other = to_instant(cx, args.get(0))?;
    Ok(cx.boolean(inst.as_i128() == other.as_i128()))
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let inst = unwrap(cx, args.this())?;
    let opts = get_options_object(cx, args.get(0))?;
    let rounding = get_to_string_rounding_options(cx, opts)?;
    let tz = match opts {
        Some(obj) => {
            let v = cx.get_named(obj, "timeZone")?;
            if cx.is_undefined(v) { None } else { Some(parse_time_zone(cx, v)?) }
        }
        None => None,
    };
    let provider = tz_provider();
    let text = inst.to_ixdtf_string_with_provider(tz, rounding, &provider).map_err(|e| to_halt(cx, e))?;
    cx.string(&text)
}

fn to_json<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let inst = unwrap(cx, args.this())?;
    let provider = tz_provider();
    let text = inst
        .to_ixdtf_string_with_provider(None, Default::default(), &provider)
        .map_err(|e| to_halt(cx, e))?;
    cx.string(&text)
}

fn to_locale_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let inst = unwrap(cx, args.this())?;
    crate::intl::date_time_format::date_to_locale(
        cx,
        inst.epoch_milliseconds() as f64,
        args.get(0),
        args.get(1),
        crate::intl::date_time_format::DateDefaults::All,
    )
}

fn to_zoned_date_time_iso<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let inst = unwrap(cx, args.this())?;
    let tz = parse_time_zone(cx, args.get(0))?;
    let provider = tz_provider();
    let zdt = inst.to_zoned_date_time_iso_with_provider(tz, &provider).map_err(|e| to_halt(cx, e))?;
    alloc_temporal(cx, cx.at(ZONED_DATE_TIME_PROTO), Class::TemporalZonedDateTime, zdt)
}
