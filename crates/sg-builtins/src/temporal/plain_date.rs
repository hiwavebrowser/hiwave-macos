//! `Temporal.PlainDate`.
use super::duration;
use super::fields::{
    check_partial_object, parse_calendar, parse_calendar_id, read_calendar_fields,
    read_calendar_opt, to_i32_trunc, to_u8_pos,
};
use super::options::{
    get_difference_settings, get_options_object, get_string_opt, parse_time_zone, to_duration,
};
use super::plain_time;
use super::{
    alloc_temporal, define_getter, get_temporal, proto_for, to_halt, tz_provider, value_of_throws,
    PLAIN_DATE_PROTO, PLAIN_DATE_TIME_PROTO, PLAIN_MONTH_DAY_PROTO, PLAIN_YEAR_MONTH_PROTO,
    ZONED_DATE_TIME_PROTO,
};
use crate::{built, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};
use temporal_rs::options::{DisplayCalendar, Overflow};
use temporal_rs::partial::PartialDate;
use temporal_rs::{PlainDate, PlainDateTime, ZonedDateTime};

pub(super) fn install<S: Store>(cx: &Scope<'_, S>, ns: Local) -> Result<(), Halt> {
    let proto = cx.at(PLAIN_DATE_PROTO);
    let ctor = cx.constructor("PlainDate", 3, construct::<S>)?;
    cx.define(ctor, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(cx, ctor, &[built("from", 1, from::<S>), built("compare", 2, compare::<S>)])?;
    cx.define(ns, cx.key("PlainDate")?, ctor, Attrs::HIDDEN)?;
    link(cx, proto, ctor)?;
    define_getter(cx, proto, "calendarId", calendar_id::<S>)?;
    define_getter(cx, proto, "era", era::<S>)?;
    define_getter(cx, proto, "eraYear", era_year::<S>)?;
    define_getter(cx, proto, "year", year::<S>)?;
    define_getter(cx, proto, "month", month::<S>)?;
    define_getter(cx, proto, "monthCode", month_code::<S>)?;
    define_getter(cx, proto, "day", day::<S>)?;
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
            built("toPlainYearMonth", 0, to_plain_year_month::<S>),
            built("toPlainMonthDay", 0, to_plain_month_day::<S>),
            built("add", 1, add::<S>),
            built("subtract", 1, subtract::<S>),
            built("with", 1, with::<S>),
            built("withCalendar", 1, with_calendar::<S>),
            built("until", 1, until::<S>),
            built("since", 1, since::<S>),
            built("equals", 1, equals::<S>),
            built("toPlainDateTime", 0, to_plain_date_time::<S>),
            built("toZonedDateTime", 1, to_zoned_date_time::<S>),
            built("toString", 0, to_string::<S>),
            built("toLocaleString", 0, to_locale_string::<S>),
            built("toJSON", 0, to_json::<S>),
            built("valueOf", 0, value_of_throws::<S>),
        ],
    )?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Temporal.PlainDate")?, Attrs::CONFIGURABLE)
}

pub(crate) fn wrap<'s, S: Store>(cx: &'s Scope<'_, S>, pd: PlainDate) -> Out<'s> {
    alloc_temporal(cx, cx.at(PLAIN_DATE_PROTO), Class::TemporalPlainDate, pd)
}

fn unwrap<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<PlainDate, Halt> {
    get_temporal(cx, val, Class::TemporalPlainDate, "Temporal.PlainDate")
}

pub(crate) fn to_plain_date<S: Store>(
    cx: &Scope<'_, S>,
    val: Local,
    opts_val: Local,
) -> Result<PlainDate, Halt> {
    if cx.is_object(val) {
        match cx.class(val) {
            Class::TemporalPlainDate => {
                let pd = unwrap(cx, val)?;
                let opts = get_options_object(cx, opts_val)?;
                let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
                return Ok(pd);
            }
            Class::TemporalPlainDateTime => {
                let pd = get_temporal::<S, PlainDateTime>(cx, val, Class::TemporalPlainDateTime, "Temporal.PlainDateTime")?.to_plain_date();
                let opts = get_options_object(cx, opts_val)?;
                let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
                return Ok(pd);
            }
            Class::TemporalZonedDateTime => {
                let pd = get_temporal::<S, ZonedDateTime>(cx, val, Class::TemporalZonedDateTime, "Temporal.ZonedDateTime")?.to_plain_date();
                let opts = get_options_object(cx, opts_val)?;
                let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
                return Ok(pd);
            }
            _ => {
                let calendar = read_calendar_opt(cx, val)?;
                let calendar_fields = read_calendar_fields(cx, val, &calendar)?;
                let opts = get_options_object(cx, opts_val)?;
                let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
                let partial = PartialDate { calendar_fields, calendar };
                return PlainDate::from_partial(partial, overflow).map_err(|e| to_halt(cx, e));
            }
        }
    }
    if cx.is_string(val) {
        let s = String::from_utf16(&cx.units(val)).map_err(|_| cx.range_error("Invalid date string"))?;
        let pd = PlainDate::from_utf8(s.as_bytes()).map_err(|e| to_halt(cx, e))?;
        let opts = get_options_object(cx, opts_val)?;
        let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
        return Ok(pd);
    }
    Err(cx.type_error("PlainDate must be a string or object"))
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor Temporal.PlainDate requires 'new'"));
    }
    let y = to_i32_trunc(cx, args.get(0), "year")?;
    let m = to_u8_pos(cx, args.get(1), "month")?;
    let d = to_u8_pos(cx, args.get(2), "day")?;
    let cal = parse_calendar_id(cx, args.get(3))?;
    let pd = PlainDate::try_new(y, m, d, cal).map_err(|e| to_halt(cx, e))?;
    let proto = proto_for(cx, &args, PLAIN_DATE_PROTO)?;
    alloc_temporal(cx, proto, Class::TemporalPlainDate, pd)
}

fn from<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pd = to_plain_date(cx, args.get(0), args.get(1))?;
    wrap(cx, pd)
}

fn compare<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let one = to_plain_date(cx, args.get(0), cx.undefined())?;
    let two = to_plain_date(cx, args.get(1), cx.undefined())?;
    Ok(cx.int(one.compare_iso(&two) as i32))
}

fn calendar_id<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    cx.string(unwrap(cx, args.this())?.calendar().identifier())
}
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

fn to_plain_year_month<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let ym = unwrap(cx, args.this())?.to_plain_year_month().map_err(|e| to_halt(cx, e))?;
    alloc_temporal(cx, cx.at(PLAIN_YEAR_MONTH_PROTO), Class::TemporalPlainYearMonth, ym)
}

fn to_plain_month_day<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let md = unwrap(cx, args.this())?.to_plain_month_day().map_err(|e| to_halt(cx, e))?;
    alloc_temporal(cx, cx.at(PLAIN_MONTH_DAY_PROTO), Class::TemporalPlainMonthDay, md)
}

fn add<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pd = unwrap(cx, args.this())?;
    let dur = to_duration(cx, args.get(0))?;
    let opts = get_options_object(cx, args.get(1))?;
    let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
    let next = pd.add(&dur, overflow).map_err(|e| to_halt(cx, e))?;
    wrap(cx, next)
}

fn subtract<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pd = unwrap(cx, args.this())?;
    let dur = to_duration(cx, args.get(0))?;
    let opts = get_options_object(cx, args.get(1))?;
    let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
    let next = pd.subtract(&dur, overflow).map_err(|e| to_halt(cx, e))?;
    wrap(cx, next)
}

fn with<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pd = unwrap(cx, args.this())?;
    let like = args.get(0);
    check_partial_object(cx, like)?;
    let fields = read_calendar_fields(cx, like, pd.calendar())?;
    let opts = get_options_object(cx, args.get(1))?;
    let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
    let next = pd.with(fields, overflow).map_err(|e| to_halt(cx, e))?;
    wrap(cx, next)
}

fn with_calendar<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pd = unwrap(cx, args.this())?;
    let arg = args.get(0);
    if cx.is_undefined(arg) {
        return Err(cx.type_error("Calendar argument is required"));
    }
    let cal = parse_calendar(cx, arg)?;
    wrap(cx, pd.with_calendar(cal))
}

fn until<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pd = unwrap(cx, args.this())?;
    let other = to_plain_date(cx, args.get(0), cx.undefined())?;
    let settings = get_difference_settings(cx, args.get(1))?;
    let dur = pd.until(&other, settings).map_err(|e| to_halt(cx, e))?;
    duration::wrap(cx, dur)
}

fn since<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pd = unwrap(cx, args.this())?;
    let other = to_plain_date(cx, args.get(0), cx.undefined())?;
    let settings = get_difference_settings(cx, args.get(1))?;
    let dur = pd.since(&other, settings).map_err(|e| to_halt(cx, e))?;
    duration::wrap(cx, dur)
}

fn equals<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pd = unwrap(cx, args.this())?;
    let other = to_plain_date(cx, args.get(0), cx.undefined())?;
    Ok(cx.boolean(pd == other))
}

fn to_plain_date_time<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pd = unwrap(cx, args.this())?;
    let t_arg = args.get(0);
    let time = if cx.is_undefined(t_arg) {
        None
    } else {
        Some(plain_time::to_plain_time(cx, t_arg, cx.undefined())?)
    };
    let pdt = pd.to_plain_date_time(time).map_err(|e| to_halt(cx, e))?;
    alloc_temporal(cx, cx.at(PLAIN_DATE_TIME_PROTO), Class::TemporalPlainDateTime, pdt)
}

fn to_zoned_date_time<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pd = unwrap(cx, args.this())?;
    let arg = args.get(0);
    let (tz, pt) = if cx.is_object(arg) && cx.class(arg) != Class::TemporalZonedDateTime {
        let tz_val = cx.get_named(arg, "timeZone")?;
        if cx.is_undefined(tz_val) {
            return Err(cx.type_error("timeZone property is required"));
        }
        let tz = parse_time_zone(cx, tz_val)?;
        let pt_val = cx.get_named(arg, "plainTime")?;
        let pt = if cx.is_undefined(pt_val) {
            None
        } else {
            Some(plain_time::to_plain_time(cx, pt_val, cx.undefined())?)
        };
        (tz, pt)
    } else {
        (parse_time_zone(cx, arg)?, None)
    };
    let provider = tz_provider();
    let zdt = pd.to_zoned_date_time_with_provider(tz, pt, &provider).map_err(|e| to_halt(cx, e))?;
    alloc_temporal(cx, cx.at(ZONED_DATE_TIME_PROTO), Class::TemporalZonedDateTime, zdt)
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pd = unwrap(cx, args.this())?;
    let opts = get_options_object(cx, args.get(0))?;
    let cal = get_string_opt::<S, DisplayCalendar>(cx, opts, "calendarName")?.unwrap_or_default();
    cx.string(&pd.to_ixdtf_string(cal))
}

fn to_json<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pd = unwrap(cx, args.this())?;
    cx.string(&pd.to_ixdtf_string(DisplayCalendar::Auto))
}

fn to_locale_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let pd = unwrap(cx, args.this())?;
    let ms = (pd.epoch_ns_for_utc().0 / 1_000_000) as i64;
    crate::intl::date_time_format::temporal_to_locale(
        cx,
        ms,
        crate::intl::date_time_format::TemporalKind::PlainDate,
        Some(pd.calendar().identifier()),
        args.get(0),
        args.get(1),
    )
}
