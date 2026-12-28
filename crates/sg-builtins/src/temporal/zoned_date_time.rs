//! `Temporal.ZonedDateTime`.
use super::fields::{
    check_partial_object, parse_calendar, parse_calendar_id, read_calendar_opt, read_zoned_fields,
};
use super::options::{
    get_difference_settings, get_options_object, get_rounding_options, get_string_opt,
    parse_time_zone, read_fractional_second_digits, to_duration,
};
use super::{duration, instant, plain_date, plain_date_time, plain_time};
use super::{
    alloc_temporal, bigint_to_i128, define_getter, get_temporal, i128_to_bigint, proto_for,
    to_halt, tz_provider, value_of_throws, ZONED_DATE_TIME_PROTO,
};
use crate::{built, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};
use std::str::FromStr;
use temporal_rs::options::{
    Disambiguation, DisplayCalendar, DisplayOffset, DisplayTimeZone, OffsetDisambiguation,
    Overflow, RoundingMode, ToStringRoundingOptions, Unit,
};
use temporal_rs::partial::PartialZonedDateTime;
use temporal_rs::provider::TransitionDirection;
use temporal_rs::ZonedDateTime;

pub(super) fn install<S: Store>(cx: &Scope<'_, S>, ns: Local) -> Result<(), Halt> {
    let proto = cx.at(ZONED_DATE_TIME_PROTO);
    let ctor = cx.constructor("ZonedDateTime", 2, construct::<S>)?;
    cx.define(ctor, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(cx, ctor, &[built("from", 1, from::<S>), built("compare", 2, compare::<S>)])?;
    cx.define(ns, cx.key("ZonedDateTime")?, ctor, Attrs::HIDDEN)?;
    link(cx, proto, ctor)?;
    define_getter(cx, proto, "calendarId", calendar_id::<S>)?;
    define_getter(cx, proto, "timeZoneId", time_zone_id::<S>)?;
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
    define_getter(cx, proto, "epochMilliseconds", epoch_ms::<S>)?;
    define_getter(cx, proto, "epochNanoseconds", epoch_ns::<S>)?;
    define_getter(cx, proto, "dayOfWeek", day_of_week::<S>)?;
    define_getter(cx, proto, "dayOfYear", day_of_year::<S>)?;
    define_getter(cx, proto, "weekOfYear", week_of_year::<S>)?;
    define_getter(cx, proto, "yearOfWeek", year_of_week::<S>)?;
    define_getter(cx, proto, "hoursInDay", hours_in_day::<S>)?;
    define_getter(cx, proto, "daysInWeek", days_in_week::<S>)?;
    define_getter(cx, proto, "daysInMonth", days_in_month::<S>)?;
    define_getter(cx, proto, "daysInYear", days_in_year::<S>)?;
    define_getter(cx, proto, "monthsInYear", months_in_year::<S>)?;
    define_getter(cx, proto, "inLeapYear", in_leap_year::<S>)?;
    define_getter(cx, proto, "offsetNanoseconds", offset_ns::<S>)?;
    define_getter(cx, proto, "offset", offset::<S>)?;
    members(
        cx,
        proto,
        &[
            built("with", 1, with::<S>),
            built("withPlainTime", 0, with_plain_time::<S>),
            built("withTimeZone", 1, with_time_zone::<S>),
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
            built("startOfDay", 0, start_of_day::<S>),
            built("getTimeZoneTransition", 1, get_time_zone_transition::<S>),
            built("toInstant", 0, to_instant::<S>),
            built("toPlainDate", 0, to_plain_date::<S>),
            built("toPlainTime", 0, to_plain_time::<S>),
            built("toPlainDateTime", 0, to_plain_date_time::<S>),
        ],
    )?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Temporal.ZonedDateTime")?, Attrs::CONFIGURABLE)
}

pub(crate) fn wrap<'s, S: Store>(cx: &'s Scope<'_, S>, zdt: ZonedDateTime) -> Out<'s> {
    alloc_temporal(cx, cx.at(ZONED_DATE_TIME_PROTO), Class::TemporalZonedDateTime, zdt)
}

fn unwrap<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<ZonedDateTime, Halt> {
    get_temporal(cx, val, Class::TemporalZonedDateTime, "Temporal.ZonedDateTime")
}

pub(crate) fn to_zoned_date_time<S: Store>(
    cx: &Scope<'_, S>,
    val: Local,
    opts_val: Local,
) -> Result<ZonedDateTime, Halt> {
    let provider = tz_provider();
    if cx.is_object(val) {
        if cx.class(val) == Class::TemporalZonedDateTime {
            let zdt = unwrap(cx, val)?;
            let opts = get_options_object(cx, opts_val)?;
            let _ = get_string_opt::<S, Disambiguation>(cx, opts, "disambiguation")?;
            let _ = get_string_opt::<S, OffsetDisambiguation>(cx, opts, "offset")?;
            let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
            return Ok(zdt);
        }
        let calendar = read_calendar_opt(cx, val)?;
        let (fields, timezone) = read_zoned_fields(cx, val, &calendar, true)?;
        let timezone = timezone.ok_or_else(|| cx.type_error("timeZone property is required"))?;
        let opts = get_options_object(cx, opts_val)?;
        let disambig = get_string_opt::<S, Disambiguation>(cx, opts, "disambiguation")?;
        let offset_opt = get_string_opt::<S, OffsetDisambiguation>(cx, opts, "offset")?;
        let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
        let partial = PartialZonedDateTime { fields, timezone: Some(timezone), calendar };
        return ZonedDateTime::from_partial_with_provider(partial, overflow, disambig, offset_opt, &provider)
            .map_err(|e| to_halt(cx, e));
    }
    if cx.is_string(val) {
        let s = String::from_utf16(&cx.units(val)).map_err(|_| cx.range_error("Invalid ZonedDateTime string"))?;
        let opts = get_options_object(cx, opts_val)?;
        let disambig = get_string_opt::<S, Disambiguation>(cx, opts, "disambiguation")?;
        let offset_opt = get_string_opt::<S, OffsetDisambiguation>(cx, opts, "offset")?;
        let _ = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
        return ZonedDateTime::from_utf8_with_provider(
            s.as_bytes(),
            disambig.unwrap_or_default(),
            offset_opt.unwrap_or(OffsetDisambiguation::Reject),
            &provider,
        )
        .map_err(|e| to_halt(cx, e));
    }
    Err(cx.type_error("ZonedDateTime must be a string or object"))
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor Temporal.ZonedDateTime requires 'new'"));
    }
    let ns = bigint_to_i128(cx, args.get(0))?;
    let tz = parse_time_zone(cx, args.get(1))?;
    let cal = parse_calendar_id(cx, args.get(2))?;
    let provider = tz_provider();
    let zdt = ZonedDateTime::try_new_with_provider(ns, tz, cal, &provider).map_err(|e| to_halt(cx, e))?;
    let proto = proto_for(cx, &args, ZONED_DATE_TIME_PROTO)?;
    alloc_temporal(cx, proto, Class::TemporalZonedDateTime, zdt)
}

fn from<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    wrap(cx, to_zoned_date_time(cx, args.get(0), args.get(1))?)
}

fn compare<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let one = to_zoned_date_time(cx, args.get(0), cx.undefined())?;
    let two = to_zoned_date_time(cx, args.get(1), cx.undefined())?;
    Ok(cx.int(one.compare_instant(&two) as i32))
}

fn calendar_id<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { cx.string(unwrap(cx, args.this())?.calendar().identifier()) }
fn time_zone_id<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let provider = tz_provider();
    let id = unwrap(cx, args.this())?.time_zone().identifier_with_provider(&provider).map_err(|e| to_halt(cx, e))?;
    cx.string(&id)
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
fn hour<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.hour()))) }
fn minute<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.minute()))) }
fn second<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.second()))) }
fn millisecond<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.millisecond()))) }
fn microsecond<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.microsecond()))) }
fn nanosecond<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.nanosecond()))) }
fn epoch_ms<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.number(unwrap(cx, args.this())?.epoch_milliseconds() as f64)) }
fn epoch_ns<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { i128_to_bigint(cx, unwrap(cx, args.this())?.epoch_nanoseconds().as_i128()) }
fn day_of_week<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.day_of_week()))) }
fn day_of_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.day_of_year()))) }
fn week_of_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    match unwrap(cx, args.this())?.week_of_year() { Some(w) => Ok(cx.int(i32::from(w))), None => Ok(cx.undefined()) }
}
fn year_of_week<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    match unwrap(cx, args.this())?.year_of_week() { Some(y) => Ok(cx.int(y)), None => Ok(cx.undefined()) }
}
fn hours_in_day<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let provider = tz_provider();
    let h = unwrap(cx, args.this())?.hours_in_day_with_provider(&provider).map_err(|e| to_halt(cx, e))?;
    Ok(cx.number(h))
}
fn days_in_week<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.days_in_week()))) }
fn days_in_month<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.days_in_month()))) }
fn days_in_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.days_in_year()))) }
fn months_in_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.int(i32::from(unwrap(cx, args.this())?.months_in_year()))) }
fn in_leap_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.boolean(unwrap(cx, args.this())?.in_leap_year())) }
fn offset_ns<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { Ok(cx.number(unwrap(cx, args.this())?.offset_nanoseconds() as f64)) }
fn offset<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> { cx.string(&unwrap(cx, args.this())?.offset()) }

fn with<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let zdt = unwrap(cx, args.this())?;
    let like = args.get(0);
    check_partial_object(cx, like)?;
    let (fields, _) = read_zoned_fields(cx, like, zdt.calendar(), false)?;
    let opts = get_options_object(cx, args.get(1))?;
    let disambig = get_string_opt::<S, Disambiguation>(cx, opts, "disambiguation")?;
    let offset_opt = get_string_opt::<S, OffsetDisambiguation>(cx, opts, "offset")?;
    let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
    let provider = tz_provider();
    let next = zdt.with_with_provider(fields, disambig, offset_opt, overflow, &provider).map_err(|e| to_halt(cx, e))?;
    wrap(cx, next)
}

fn with_plain_time<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let zdt = unwrap(cx, args.this())?;
    let arg = args.get(0);
    let time = if cx.is_undefined(arg) { None } else { Some(plain_time::to_plain_time(cx, arg, cx.undefined())?) };
    let provider = tz_provider();
    wrap(cx, zdt.with_plain_time_and_provider(time, &provider).map_err(|e| to_halt(cx, e))?)
}

fn with_time_zone<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let zdt = unwrap(cx, args.this())?;
    let tz = parse_time_zone(cx, args.get(0))?;
    let provider = tz_provider();
    wrap(cx, zdt.with_time_zone_with_provider(tz, &provider).map_err(|e| to_halt(cx, e))?)
}

fn with_calendar<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let zdt = unwrap(cx, args.this())?;
    let arg = args.get(0);
    if cx.is_undefined(arg) {
        return Err(cx.type_error("Calendar argument is required"));
    }
    wrap(cx, zdt.with_calendar(parse_calendar(cx, arg)?))
}

fn add<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let zdt = unwrap(cx, args.this())?;
    let dur = to_duration(cx, args.get(0))?;
    let opts = get_options_object(cx, args.get(1))?;
    let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
    let provider = tz_provider();
    wrap(cx, zdt.add_with_provider(&dur, overflow, &provider).map_err(|e| to_halt(cx, e))?)
}

fn subtract<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let zdt = unwrap(cx, args.this())?;
    let dur = to_duration(cx, args.get(0))?;
    let opts = get_options_object(cx, args.get(1))?;
    let overflow = get_string_opt::<S, Overflow>(cx, opts, "overflow")?;
    let provider = tz_provider();
    wrap(cx, zdt.subtract_with_provider(&dur, overflow, &provider).map_err(|e| to_halt(cx, e))?)
}

fn until<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let zdt = unwrap(cx, args.this())?;
    let other = to_zoned_date_time(cx, args.get(0), cx.undefined())?;
    let settings = get_difference_settings(cx, args.get(1))?;
    let provider = tz_provider();
    duration::wrap(cx, zdt.until_with_provider(&other, settings, &provider).map_err(|e| to_halt(cx, e))?)
}

fn since<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let zdt = unwrap(cx, args.this())?;
    let other = to_zoned_date_time(cx, args.get(0), cx.undefined())?;
    let settings = get_difference_settings(cx, args.get(1))?;
    let provider = tz_provider();
    duration::wrap(cx, zdt.since_with_provider(&other, settings, &provider).map_err(|e| to_halt(cx, e))?)
}

fn round<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let zdt = unwrap(cx, args.this())?;
    let (opts, _) = get_rounding_options(cx, args.get(0), false)?;
    let provider = tz_provider();
    wrap(cx, zdt.round_with_provider(opts, &provider).map_err(|e| to_halt(cx, e))?)
}

fn equals<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let zdt = unwrap(cx, args.this())?;
    let other = to_zoned_date_time(cx, args.get(0), cx.undefined())?;
    let provider = tz_provider();
    Ok(cx.boolean(zdt.equals_with_provider(&other, &provider).map_err(|e| to_halt(cx, e))?))
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let zdt = unwrap(cx, args.this())?;
    let opts = get_options_object(cx, args.get(0))?;
    let cal = get_string_opt::<S, DisplayCalendar>(cx, opts, "calendarName")?.unwrap_or_default();
    let precision = read_fractional_second_digits(cx, opts)?;
    let disp_offset = get_string_opt::<S, DisplayOffset>(cx, opts, "offset")?.unwrap_or_default();
    let rounding_mode = get_string_opt::<S, RoundingMode>(cx, opts, "roundingMode")?;
    let smallest_unit = get_string_opt::<S, Unit>(cx, opts, "smallestUnit")?;
    let disp_tz = get_string_opt::<S, DisplayTimeZone>(cx, opts, "timeZoneName")?.unwrap_or_default();
    let rounding = ToStringRoundingOptions { precision, smallest_unit, rounding_mode };
    let provider = tz_provider();
    let text = zdt
        .to_ixdtf_string_with_provider(disp_offset, disp_tz, cal, rounding, &provider)
        .map_err(|e| to_halt(cx, e))?;
    cx.string(&text)
}

fn to_json<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let zdt = unwrap(cx, args.this())?;
    let provider = tz_provider();
    let text = zdt
        .to_ixdtf_string_with_provider(
            DisplayOffset::Auto,
            DisplayTimeZone::Auto,
            DisplayCalendar::Auto,
            Default::default(),
            &provider,
        )
        .map_err(|e| to_halt(cx, e))?;
    cx.string(&text)
}

fn to_locale_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let zdt = unwrap(cx, args.this())?;
    let provider = tz_provider();
    let tz_id = zdt.time_zone().identifier_with_provider(&provider).map_err(|e| to_halt(cx, e))?;
    crate::intl::date_time_format::zoned_to_locale(
        cx,
        zdt.epoch_milliseconds(),
        &tz_id,
        zdt.calendar().identifier(),
        args.get(0),
        args.get(1),
    )
}

fn start_of_day<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let zdt = unwrap(cx, args.this())?;
    let provider = tz_provider();
    wrap(cx, zdt.start_of_day_with_provider(&provider).map_err(|e| to_halt(cx, e))?)
}

fn get_time_zone_transition<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let zdt = unwrap(cx, args.this())?;
    let arg = args.get(0);
    if cx.is_undefined(arg) {
        return Err(cx.type_error("direction argument is required"));
    }
    let dir = if cx.is_string(arg) {
        let s = String::from_utf16(&cx.units(arg)).map_err(|_| cx.range_error("Invalid direction"))?;
        TransitionDirection::from_str(&s).map_err(|_| cx.range_error("Invalid direction"))?
    } else {
        let opts = get_options_object(cx, arg)?;
        get_string_opt::<S, TransitionDirection>(cx, opts, "direction")?
            .ok_or_else(|| cx.range_error("direction option is required"))?
    };
    let provider = tz_provider();
    match zdt.get_time_zone_transition_with_provider(dir, &provider).map_err(|e| to_halt(cx, e))? {
        Some(next) => wrap(cx, next),
        None => Ok(cx.null()),
    }
}

fn to_instant<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    instant::wrap(cx, unwrap(cx, args.this())?.to_instant())
}
fn to_plain_date<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    plain_date::wrap(cx, unwrap(cx, args.this())?.to_plain_date())
}
fn to_plain_time<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    plain_time::wrap(cx, unwrap(cx, args.this())?.to_plain_time())
}
fn to_plain_date_time<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    plain_date_time::wrap(cx, unwrap(cx, args.this())?.to_plain_date_time())
}
