//! `Temporal.PlainDateTime`.
use super::duration;
use super::fields::{
    check_partial_object, parse_calendar, parse_calendar_id, read_calendar_opt,
    read_date_time_fields, to_i32_trunc, to_u16_nonneg, to_u8_nonneg, to_u8_pos,
};
use super::options::{
    get_difference_settings, get_options_object, get_rounding_options, get_string_opt,
    get_to_string_rounding_options, parse_time_zone, to_duration,
};
use super::{plain_date, plain_time};
use super::{
    alloc_temporal, define_getter, get_temporal, proto_for, to_halt, tz_provider, value_of_throws,
    PLAIN_DATE_TIME_PROTO, ZONED_DATE_TIME_PROTO,
};
use crate::{built, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};
use temporal_rs::options::{Disambiguation, DisplayCalendar, Overflow};
use temporal_rs::partial::PartialDateTime;
use temporal_rs::{PlainDate, PlainDateTime, ZonedDateTime};

pub(super) fn install<S: Store>(cx: &Scope<'_, S>, ns: Local) -> Result<(), Halt> {
    let proto = cx.at(PLAIN_DATE_TIME_PROTO);
    let ctor = cx.constructor("PlainDateTime", 3, construct::<S>)?;
    cx.define(ctor, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(cx, ctor, &[built("from", 1, from::<S>), built("compare", 2, compare::<S>)])?;
    cx.define(ns, cx.key("PlainDateTime")?, ctor, Attrs::HIDDEN)?;
    link(cx, proto, ctor)?;
    define_getter(cx, proto, "calendarId", calendar_id::<S>)?;
    define_getter(cx, proto, "era", era::<S>)?;
    define_getter(cx, proto, "eraYear", era_year::<S>)?;
    define_getter(cx, proto, "year", year::<S>)?;
    define_getter(cx, proto, "month", month::<S>)?;
    define_getter(cx, proto, "monthCode", month_code::<S>)?;
    define_getter(cx, proto, "day", day::<S>)?;
    define_getter(cx, proto, "hour", hour::<S>)?;
    define_getter(cx, proto, "minute", minute::<S>)?;
    define_getter(cx, proto, "second", second::<S>)?;
    define_getter(cx, proto, "millisecond", millisecond::<S>)?;
    define_getter(cx, proto, "microsecond", microsecond::<S>)?;
    define_getter(cx, proto, "nanosecond", nanosecond::<S>)?;
    define_getter(cx, proto, "dayOfWeek", day_of_week::<S>)?;
    define_getter(cx, proto, "dayOfYear", day_of_year::<S>)?;
    define_getter(cx, proto, "weekOfYear", week_of_year::<S>)?;
    define_getter(cx, proto, "yearOfWeek", year_of_week::<S>)?;
    define_getter(cx, proto, "daysInWeek", days_in_week::<S>)?;
    define_getter(cx, proto, "daysInMonth", days_in_month::<S>)?;
    define_getter(cx, proto, "daysInYear", days_in_year::<S>)?;
    define_getter(cx, proto, "monthsInYear", months_in_year::<S>)?;
    define_getter(cx, proto, "inLeapYear", in_leap_year::<S>)?;
    members(
        cx,
        proto,
        &[
            built("with", 1, with::<S>),
            built("withPlainTime", 0, with_plain_time::<S>),
            built("withCalendar", 1, with_calendar::<S>),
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
            built("toZonedDateTime", 1, to_zoned_date_time::<S>),
            built("toPlainDate", 0, to_plain_date::<S>),
            built("toPlainTime", 0, to_plain_time::<S>),
        ],
    )?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Temporal.PlainDateTime")?, Attrs::CONFIGURABLE)
}

pub(crate) fn wrap<'s, S: Store>(cx: &'s Scope<'_, S>, pdt: PlainDateTime) -> Out<'s> {
    alloc_temporal(cx, cx.at(PLAIN_DATE_TIME_PROTO), Class::TemporalPlainDateTime, pdt)
}

fn unwrap<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<PlainDateTime, Halt> {
    get_temporal(cx, val, Class::TemporalPlainDateTime, "Temporal.PlainDateTime")
}

pub(crate) fn to_plain_date_time<S: Store>(
    cx: &Scope<'_, S>,
    val: Local,
    opts_val: Local,
) -> Result<PlainDateTime, Halt> {
    if cx.is_object(val) {
        match cx.class(val) {
            Class::TemporalPlainDateTime => {
                let pdt = unwrap(cx, val)?;
                let opts = get_options_object(cx, opts_val)?;
                let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
                return Ok(pdt);
            }
            Class::TemporalPlainDate => {
                let pd: PlainDate = get_temporal(cx, val, Class::TemporalPlainDate, "Temporal.PlainDate")?;
                let opts = get_options_object(cx, opts_val)?;
                let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
                return pd.to_plain_date_time(None).map_err(|e| to_halt(cx, e));
            }
            Class::TemporalZonedDateTime => {
                let zdt: ZonedDateTime = get_temporal(cx, val, Class::TemporalZonedDateTime, "Temporal.ZonedDateTime")?;
                let opts = get_options_object(cx, opts_val)?;
                let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
                return Ok(zdt.to_plain_date_time());
            }
            _ => {
                let calendar = read_calendar_opt(cx, val)?;
                let fields = read_date_time_fields(cx, val, &calendar)?;
                let opts = get_options_object(cx, opts_val)?;
                let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
                let partial = PartialDateTime { fields, calendar };
                return PlainDateTime::from_partial(partial, overflow).map_err(|e| to_halt(cx, e));
            }
        }
    }
    if cx.is_string(val) {
        let s = String::from_utf16(&cx.units(val)).map_err(|_| cx.range_error("Invalid datetime string"))?;
        let pdt = PlainDateTime::from_utf8(s.as_bytes()).map_err(|e| to_halt(cx, e))?;
        let opts = get_options_object(cx, opts_val)?;
        let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
        return Ok(pdt);
    }
    Err(cx.type_error("PlainDateTime must be a string or object"))
}

fn opt_u8<S: Store>(cx: &Scope<'_, S>, val: Local, name: &str) -> Result<u8, Halt> {
    if cx.is_undefined(val) { Ok(0) } else { to_u8_nonneg(cx, val, name) }
}
fn opt_u16<S: Store>(cx: &Scope<'_, S>, val: Local, name: &str) -> Result<u16, Halt> {
    if cx.is_undefined(val) { Ok(0) } else { to_u16_nonneg(cx, val, name) }
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor Temporal.PlainDateTime requires 'new'"));
    }
    let y = to_i32_trunc(cx, args.get(0), "year")?;
    let m = to_u8_pos(cx, args.get(1), "month")?;
    let d = to_u8_pos(cx, args.get(2), "day")?;
    let h = opt_u8(cx, args.get(3), "hour")?;
    let mi = opt_u8(cx, args.get(4), "minute")?;
    let s = opt_u8(cx, args.get(5), "second")?;
    let ms = opt_u16(cx, args.get(6), "millisecond")?;
    let us = opt_u16(cx, args.get(7), "microsecond")?;
    let ns = opt_u16(cx, args.get(8), "nanosecond")?;
    let cal = parse_calendar_id(cx, args.get(9))?;
    let pdt = PlainDateTime::try_new(y, m, d, h, mi, s, ms, us, ns, cal).map_err(|e| to_halt(cx, e))?;
    let proto = proto_for(cx, &args, PLAIN_DATE_TIME_PROTO)?;
    alloc_temporal(cx, proto, Class::TemporalPlainDateTime, pdt)
}

fn from<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    wrap(cx, to_plain_date_time(cx, args.get(0), args.get(1))?)
}

fn compare<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let one = to_plain_date_time(cx, args.get(0), cx.undefined())?;
    let two = to_plain_date_time(cx, args.get(1), cx.undefined())?;
    Ok(cx.int(one.compare_iso(&two) as i32))
}

fn calendar_id<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { cx.string(unwrap(cx, args.this())?.calendar().identifier()) }
fn era<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    match unwrap(cx, args.this())?.era() { Some(e) => cx.string(e.as_str()), None => Ok(cx.undefined()) }
}
fn era_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    match unwrap(cx, args.this())?.era_year() { Some(y) => Ok(cx.int(y)), None => Ok(cx.undefined()) }
}
fn year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(unwrap(cx, args.this())?.year())) }
fn month<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.month()))) }
fn month_code<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { cx.string(unwrap(cx, args.this())?.month_code().as_str()) }
fn day<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.day()))) }
fn hour<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.hour()))) }
fn minute<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.minute()))) }
fn second<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.second()))) }
fn millisecond<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.millisecond()))) }
fn microsecond<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.microsecond()))) }
fn nanosecond<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.nanosecond()))) }
fn day_of_week<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.day_of_week()))) }
fn day_of_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.day_of_year()))) }
fn week_of_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    match unwrap(cx, args.this())?.week_of_year() { Some(w) => Ok(cx.int(i32::from(w))), None => Ok(cx.undefined()) }
}
fn year_of_week<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    match unwrap(cx, args.this())?.year_of_week() { Some(y) => Ok(cx.int(y)), None => Ok(cx.undefined()) }
}
fn days_in_week<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.days_in_week()))) }
fn days_in_month<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.days_in_month()))) }
fn days_in_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.days_in_year()))) }
fn months_in_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.months_in_year()))) }
fn in_leap_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.boolean(unwrap(cx, args.this())?.in_leap_year())) }

fn with<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pdt = unwrap(cx, args.this())?;
    let like = args.get(0);
    check_partial_object(cx, like)?;
    let fields = read_date_time_fields(cx, like, pdt.calendar())?;
    let opts = get_options_object(cx, args.get(1))?;
    let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
    wrap(cx, pdt.with(fields, overflow).map_err(|e| to_halt(cx, e))?)
}

fn with_plain_time<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pdt = unwrap(cx, args.this())?;
    let arg = args.get(0);
    let time = if cx.is_undefined(arg) { None } else { Some(plain_time::to_plain_time(cx, arg, cx.undefined())?) };
    wrap(cx, pdt.with_time(time).map_err(|e| to_halt(cx, e))?)
}

fn with_calendar<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pdt = unwrap(cx, args.this())?;
    let arg = args.get(0);
    if cx.is_undefined(arg) {
        return Err(cx.type_error("Calendar argument is required"));
    }
    wrap(cx, pdt.with_calendar(parse_calendar(cx, arg)?))
}

fn add<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pdt = unwrap(cx, args.this())?;
    let dur = to_duration(cx, args.get(0))?;
    let opts = get_options_object(cx, args.get(1))?;
    let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
    wrap(cx, pdt.add(&dur, overflow).map_err(|e| to_halt(cx, e))?)
}

fn subtract<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pdt = unwrap(cx, args.this())?;
    let dur = to_duration(cx, args.get(0))?;
    let opts = get_options_object(cx, args.get(1))?;
    let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
    wrap(cx, pdt.subtract(&dur, overflow).map_err(|e| to_halt(cx, e))?)
}

fn until<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pdt = unwrap(cx, args.this())?;
    let other = to_plain_date_time(cx, args.get(0), cx.undefined())?;
    let settings = get_difference_settings(cx, args.get(1))?;
    duration::wrap(cx, pdt.until(&other, settings).map_err(|e| to_halt(cx, e))?)
}

fn since<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pdt = unwrap(cx, args.this())?;
    let other = to_plain_date_time(cx, args.get(0), cx.undefined())?;
    let settings = get_difference_settings(cx, args.get(1))?;
    duration::wrap(cx, pdt.since(&other, settings).map_err(|e| to_halt(cx, e))?)
}

fn round<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pdt = unwrap(cx, args.this())?;
    let (opts, _) = get_rounding_options(cx, args.get(0), false)?;
    wrap(cx, pdt.round(opts).map_err(|e| to_halt(cx, e))?)
}

fn equals<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pdt = unwrap(cx, args.this())?;
    let other = to_plain_date_time(cx, args.get(0), cx.undefined())?;
    Ok(cx.boolean(pdt == other))
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pdt = unwrap(cx, args.this())?;
    let opts = get_options_object(cx, args.get(0))?;
    let cal = get_string_opt::<S, DisplayCalendar>(cx, opts, "calendarName")?.unwrap_or_default();
    let rounding = get_to_string_rounding_options(cx, opts)?;
    cx.string(&pdt.to_ixdtf_string(rounding, cal).map_err(|e| to_halt(cx, e))?)
}

fn to_json<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pdt = unwrap(cx, args.this())?;
    cx.string(&pdt.to_ixdtf_string(Default::default(), DisplayCalendar::Auto).map_err(|e| to_halt(cx, e))?)
}

fn to_locale_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pdt = unwrap(cx, args.this())?;
    let ms = (pdt.epoch_ns_for_utc().0 / 1_000_000) as i64;
    crate::intl::date_time_format::temporal_to_locale(
        cx,
        ms,
        crate::intl::date_time_format::TemporalKind::PlainDateTime,
        Some(pdt.calendar().identifier()),
        args.get(0),
        args.get(1),
    )
}

fn to_zoned_date_time<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pdt = unwrap(cx, args.this())?;
    let tz = parse_time_zone(cx, args.get(0))?;
    let opts = get_options_object(cx, args.get(1))?;
    let disambig = get_string_opt::<S, Disambiguation>(cx, opts, "disambiguation")?.unwrap_or_default();
    let provider = tz_provider();
    let zdt = pdt.to_zoned_date_time_with_provider(tz, disambig, &provider).map_err(|e| to_halt(cx, e))?;
    alloc_temporal(cx, cx.at(ZONED_DATE_TIME_PROTO), Class::TemporalZonedDateTime, zdt)
}

fn to_plain_date<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    plain_date::wrap(cx, unwrap(cx, args.this())?.to_plain_date())
}

fn to_plain_time<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    plain_time::wrap(cx, unwrap(cx, args.this())?.to_plain_time())
}
