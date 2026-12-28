//! `Temporal.PlainYearMonth`.
use super::duration;
use super::fields::{
    check_partial_object, parse_calendar_id, read_calendar_fields, read_calendar_opt,
    read_year_month_fields, to_i32_trunc, to_u8_pos,
};
use super::options::{get_difference_settings, get_options_object, get_string_opt, to_duration};
use super::plain_date;
use super::{
    alloc_temporal, define_getter, get_temporal, proto_for, to_halt, value_of_throws,
    PLAIN_YEAR_MONTH_PROTO,
};
use crate::{built, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};
use temporal_rs::options::{DisplayCalendar, Overflow};
use temporal_rs::partial::PartialYearMonth;
use temporal_rs::PlainYearMonth;

pub(super) fn install<S: Store>(cx: &Scope<'_, S>, ns: Local) -> Result<(), Halt> {
    let proto = cx.at(PLAIN_YEAR_MONTH_PROTO);
    let ctor = cx.constructor("PlainYearMonth", 2, construct::<S>)?;
    cx.define(ctor, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(cx, ctor, &[built("from", 1, from::<S>), built("compare", 2, compare::<S>)])?;
    cx.define(ns, cx.key("PlainYearMonth")?, ctor, Attrs::HIDDEN)?;
    link(cx, proto, ctor)?;
    define_getter(cx, proto, "calendarId", calendar_id::<S>)?;
    define_getter(cx, proto, "era", era::<S>)?;
    define_getter(cx, proto, "eraYear", era_year::<S>)?;
    define_getter(cx, proto, "year", year::<S>)?;
    define_getter(cx, proto, "month", month::<S>)?;
    define_getter(cx, proto, "monthCode", month_code::<S>)?;
    define_getter(cx, proto, "daysInYear", days_in_year::<S>)?;
    define_getter(cx, proto, "daysInMonth", days_in_month::<S>)?;
    define_getter(cx, proto, "monthsInYear", months_in_year::<S>)?;
    define_getter(cx, proto, "inLeapYear", in_leap_year::<S>)?;
    members(
        cx,
        proto,
        &[
            built("with", 1, with::<S>),
            built("add", 1, add::<S>),
            built("subtract", 1, subtract::<S>),
            built("until", 1, until::<S>),
            built("since", 1, since::<S>),
            built("equals", 1, equals::<S>),
            built("toString", 0, to_string::<S>),
            built("toLocaleString", 0, to_locale_string::<S>),
            built("toJSON", 0, to_json::<S>),
            built("valueOf", 0, value_of_throws::<S>),
            built("toPlainDate", 1, to_plain_date::<S>),
        ],
    )?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Temporal.PlainYearMonth")?, Attrs::CONFIGURABLE)
}

pub(crate) fn wrap<'s, S: Store>(cx: &'s Scope<'_, S>, ym: PlainYearMonth) -> Out<'s> {
    alloc_temporal(cx, cx.at(PLAIN_YEAR_MONTH_PROTO), Class::TemporalPlainYearMonth, ym)
}

fn unwrap<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<PlainYearMonth, Halt> {
    get_temporal(cx, val, Class::TemporalPlainYearMonth, "Temporal.PlainYearMonth")
}

pub(crate) fn to_plain_year_month<S: Store>(
    cx: &Scope<'_, S>,
    val: Local,
    opts_val: Local,
) -> Result<PlainYearMonth, Halt> {
    if cx.is_object(val) {
        if cx.class(val) == Class::TemporalPlainYearMonth {
            let ym = unwrap(cx, val)?;
            let opts = get_options_object(cx, opts_val)?;
            let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
            return Ok(ym);
        }
        let calendar = read_calendar_opt(cx, val)?;
        let calendar_fields = read_year_month_fields(cx, val, &calendar)?;
        let opts = get_options_object(cx, opts_val)?;
        let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
        let partial = PartialYearMonth { calendar_fields, calendar };
        return PlainYearMonth::from_partial(partial, overflow).map_err(|e| to_halt(cx, e));
    }
    if cx.is_string(val) {
        let s = String::from_utf16(&cx.units(val)).map_err(|_| cx.range_error("Invalid year-month string"))?;
        let ym = PlainYearMonth::from_utf8(s.as_bytes()).map_err(|e| to_halt(cx, e))?;
        let opts = get_options_object(cx, opts_val)?;
        let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
        return Ok(ym);
    }
    Err(cx.type_error("PlainYearMonth must be a string or object"))
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor Temporal.PlainYearMonth requires 'new'"));
    }
    let y = to_i32_trunc(cx, args.get(0), "year")?;
    let m = to_u8_pos(cx, args.get(1), "month")?;
    let cal = parse_calendar_id(cx, args.get(2))?;
    let ref_day = if cx.is_undefined(args.get(3)) {
        None
    } else {
        Some(to_u8_pos(cx, args.get(3), "referenceDay")?)
    };
    let ym = PlainYearMonth::new_with_overflow(y, m, ref_day, cal, Overflow::Reject)
        .map_err(|e| to_halt(cx, e))?;
    let proto = proto_for(cx, &args, PLAIN_YEAR_MONTH_PROTO)?;
    alloc_temporal(cx, proto, Class::TemporalPlainYearMonth, ym)
}

fn from<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    wrap(cx, to_plain_year_month(cx, args.get(0), args.get(1))?)
}

fn compare<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let one = to_plain_year_month(cx, args.get(0), cx.undefined())?;
    let two = to_plain_year_month(cx, args.get(1), cx.undefined())?;
    Ok(cx.int(one.compare_iso(&two) as i32))
}

fn calendar_id<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { cx.string(unwrap(cx, args.this())?.calendar_id()) }
fn era<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    match unwrap(cx, args.this())?.era() { Some(e) => cx.string(e.as_str()), None => Ok(cx.undefined()) }
}
fn era_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    match unwrap(cx, args.this())?.era_year() { Some(y) => Ok(cx.int(y)), None => Ok(cx.undefined()) }
}
fn year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(unwrap(cx, args.this())?.year())) }
fn month<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.month()))) }
fn month_code<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { cx.string(unwrap(cx, args.this())?.month_code().as_str()) }
fn days_in_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.days_in_year()))) }
fn days_in_month<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.days_in_month()))) }
fn months_in_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.months_in_year()))) }
fn in_leap_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.boolean(unwrap(cx, args.this())?.in_leap_year())) }

fn with<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let ym = unwrap(cx, args.this())?;
    let like = args.get(0);
    check_partial_object(cx, like)?;
    let fields = read_year_month_fields(cx, like, ym.calendar())?;
    let opts = get_options_object(cx, args.get(1))?;
    let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
    wrap(cx, ym.with(fields, overflow).map_err(|e| to_halt(cx, e))?)
}

fn add<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let ym = unwrap(cx, args.this())?;
    let dur = to_duration(cx, args.get(0))?;
    let opts = get_options_object(cx, args.get(1))?;
    let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?.unwrap_or_default();
    wrap(cx, ym.add(&dur, overflow).map_err(|e| to_halt(cx, e))?)
}

fn subtract<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let ym = unwrap(cx, args.this())?;
    let dur = to_duration(cx, args.get(0))?;
    let opts = get_options_object(cx, args.get(1))?;
    let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?.unwrap_or_default();
    wrap(cx, ym.subtract(&dur, overflow).map_err(|e| to_halt(cx, e))?)
}

fn until<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let ym = unwrap(cx, args.this())?;
    let other = to_plain_year_month(cx, args.get(0), cx.undefined())?;
    let settings = get_difference_settings(cx, args.get(1))?;
    duration::wrap(cx, ym.until(&other, settings).map_err(|e| to_halt(cx, e))?)
}

fn since<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let ym = unwrap(cx, args.this())?;
    let other = to_plain_year_month(cx, args.get(0), cx.undefined())?;
    let settings = get_difference_settings(cx, args.get(1))?;
    duration::wrap(cx, ym.since(&other, settings).map_err(|e| to_halt(cx, e))?)
}

fn equals<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let ym = unwrap(cx, args.this())?;
    let other = to_plain_year_month(cx, args.get(0), cx.undefined())?;
    Ok(cx.boolean(ym == other))
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let ym = unwrap(cx, args.this())?;
    let opts = get_options_object(cx, args.get(0))?;
    let cal = get_string_opt::<S, DisplayCalendar>(cx, opts, "calendarName")?.unwrap_or_default();
    cx.string(&ym.to_ixdtf_string(cal))
}

fn to_json<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let ym = unwrap(cx, args.this())?;
    cx.string(&ym.to_ixdtf_string(DisplayCalendar::Auto))
}

fn to_locale_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let ym = unwrap(cx, args.this())?;
    let ms = (ym.epoch_ns_for_utc().0 / 1_000_000) as i64;
    crate::intl::date_time_format::temporal_to_locale(
        cx,
        ms,
        crate::intl::date_time_format::TemporalKind::PlainYearMonth,
        Some(ym.calendar_id()),
        args.get(0),
        args.get(1),
    )
}

fn to_plain_date<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let ym = unwrap(cx, args.this())?;
    let arg = args.get(0);
    if !cx.is_object(arg) {
        return Err(cx.type_error("PlainYearMonth.prototype.toPlainDate requires an object"));
    }
    let day_fields = read_calendar_fields(cx, arg, ym.calendar())?;
    plain_date::wrap(cx, ym.to_plain_date(Some(day_fields)).map_err(|e| to_halt(cx, e))?)
}
