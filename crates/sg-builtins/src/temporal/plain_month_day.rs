//! `Temporal.PlainMonthDay`.
use super::fields::{
    check_partial_object, parse_calendar_id, read_calendar_fields, read_calendar_opt, to_i32_trunc,
    to_u8_pos,
};
use super::options::{get_options_object, get_string_opt};
use super::plain_date;
use super::{
    alloc_temporal, define_getter, get_temporal, proto_for, to_halt, value_of_throws,
    PLAIN_MONTH_DAY_PROTO,
};
use crate::{built, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};
use temporal_rs::options::{DisplayCalendar, Overflow};
use temporal_rs::partial::PartialDate;
use temporal_rs::PlainMonthDay;

pub(super) fn install<S: Store>(cx: &Scope<'_, S>, ns: Local) -> Result<(), Halt> {
    let proto = cx.at(PLAIN_MONTH_DAY_PROTO);
    let ctor = cx.constructor("PlainMonthDay", 2, construct::<S>)?;
    cx.define(ctor, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(cx, ctor, &[built("from", 1, from::<S>)])?;
    cx.define(ns, cx.key("PlainMonthDay")?, ctor, Attrs::HIDDEN)?;
    link(cx, proto, ctor)?;
    define_getter(cx, proto, "calendarId", calendar_id::<S>)?;
    define_getter(cx, proto, "monthCode", month_code::<S>)?;
    define_getter(cx, proto, "day", day::<S>)?;
    members(
        cx,
        proto,
        &[
            built("with", 1, with::<S>),
            built("equals", 1, equals::<S>),
            built("toString", 0, to_string::<S>),
            built("toLocaleString", 0, to_locale_string::<S>),
            built("toJSON", 0, to_json::<S>),
            built("valueOf", 0, value_of_throws::<S>),
            built("toPlainDate", 1, to_plain_date::<S>),
        ],
    )?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Temporal.PlainMonthDay")?, Attrs::CONFIGURABLE)
}

pub(crate) fn wrap<'s, S: Store>(cx: &'s Scope<'_, S>, md: PlainMonthDay) -> Out<'s> {
    alloc_temporal(cx, cx.at(PLAIN_MONTH_DAY_PROTO), Class::TemporalPlainMonthDay, md)
}

fn unwrap<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<PlainMonthDay, Halt> {
    get_temporal(cx, val, Class::TemporalPlainMonthDay, "Temporal.PlainMonthDay")
}

pub(crate) fn to_plain_month_day<S: Store>(
    cx: &Scope<'_, S>,
    val: Local,
    opts_val: Local,
) -> Result<PlainMonthDay, Halt> {
    if cx.is_object(val) {
        if cx.class(val) == Class::TemporalPlainMonthDay {
            let md = unwrap(cx, val)?;
            let opts = get_options_object(cx, opts_val)?;
            let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
            return Ok(md);
        }
        let calendar = read_calendar_opt(cx, val)?;
        let calendar_fields = read_calendar_fields(cx, val, &calendar)?;
        let opts = get_options_object(cx, opts_val)?;
        let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
        let partial = PartialDate { calendar_fields, calendar };
        return PlainMonthDay::from_partial(partial, overflow).map_err(|e| to_halt(cx, e));
    }
    if cx.is_string(val) {
        let s = String::from_utf16(&cx.units(val)).map_err(|_| cx.range_error("Invalid month-day string"))?;
        let md = PlainMonthDay::from_utf8(s.as_bytes()).map_err(|e| to_halt(cx, e))?;
        let opts = get_options_object(cx, opts_val)?;
        let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
        return Ok(md);
    }
    Err(cx.type_error("PlainMonthDay must be a string or object"))
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor Temporal.PlainMonthDay requires 'new'"));
    }
    let m = to_u8_pos(cx, args.get(0), "month")?;
    let d = to_u8_pos(cx, args.get(1), "day")?;
    let cal = parse_calendar_id(cx, args.get(2))?;
    let ref_year = if cx.is_undefined(args.get(3)) {
        None
    } else {
        Some(to_i32_trunc(cx, args.get(3), "referenceYear")?)
    };
    let md = PlainMonthDay::new_with_overflow(m, d, cal, Overflow::Reject, ref_year)
        .map_err(|e| to_halt(cx, e))?;
    let proto = proto_for(cx, &args, PLAIN_MONTH_DAY_PROTO)?;
    alloc_temporal(cx, proto, Class::TemporalPlainMonthDay, md)
}

fn from<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    wrap(cx, to_plain_month_day(cx, args.get(0), args.get(1))?)
}

fn calendar_id<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { cx.string(unwrap(cx, args.this())?.calendar_id()) }
fn month_code<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { cx.string(unwrap(cx, args.this())?.month_code().as_str()) }
fn day<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.day()))) }

fn with<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let md = unwrap(cx, args.this())?;
    let like = args.get(0);
    check_partial_object(cx, like)?;
    let fields = read_calendar_fields(cx, like, md.calendar())?;
    let opts = get_options_object(cx, args.get(1))?;
    let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
    wrap(cx, md.with(fields, overflow).map_err(|e| to_halt(cx, e))?)
}

fn equals<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let md = unwrap(cx, args.this())?;
    let other = to_plain_month_day(cx, args.get(0), cx.undefined())?;
    Ok(cx.boolean(md == other))
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let md = unwrap(cx, args.this())?;
    let opts = get_options_object(cx, args.get(0))?;
    let cal = get_string_opt::<S, DisplayCalendar>(cx, opts, "calendarName")?.unwrap_or_default();
    cx.string(&md.to_ixdtf_string(cal))
}

fn to_json<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let md = unwrap(cx, args.this())?;
    cx.string(&md.to_ixdtf_string(DisplayCalendar::Auto))
}

fn to_locale_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let md = unwrap(cx, args.this())?;
    let ms = (md.epoch_ns_for_utc().0 / 1_000_000) as i64;
    crate::intl::date_time_format::temporal_to_locale(
        cx,
        ms,
        crate::intl::date_time_format::TemporalKind::PlainMonthDay,
        Some(md.calendar_id()),
        args.get(0),
        args.get(1),
    )
}

fn to_plain_date<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let md = unwrap(cx, args.this())?;
    let arg = args.get(0);
    if !cx.is_object(arg) {
        return Err(cx.type_error("PlainMonthDay.prototype.toPlainDate requires an object"));
    }
    let year_fields = read_calendar_fields(cx, arg, md.calendar())?;
    plain_date::wrap(cx, md.to_plain_date(Some(year_fields)).map_err(|e| to_halt(cx, e))?)
}
