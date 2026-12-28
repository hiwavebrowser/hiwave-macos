//! Shared field-bag and calendar/time parsing helpers for `Temporal`.
use super::options::parse_time_zone;
use super::{get_temporal, to_halt};
use sg_vm::{Class, Halt, Local, Scope, Store};
use std::str::FromStr;
use temporal_rs::fields::{CalendarFields, DateTimeFields, YearMonthCalendarFields, ZonedDateTimeFields};
use temporal_rs::partial::PartialTime;
use temporal_rs::{
    Calendar, MonthCode, PlainDate, PlainDateTime, PlainMonthDay, PlainYearMonth, TimeZone,
    TinyAsciiStr, UtcOffset, ZonedDateTime,
};

pub(crate) fn is_temporal_object<S: Store>(cx: &Scope<'_, S>, val: Local) -> bool {
    cx.is_object(val)
        && matches!(
            cx.class(val),
            Class::TemporalInstant
                | Class::TemporalDuration
                | Class::TemporalPlainDate
                | Class::TemporalPlainTime
                | Class::TemporalPlainDateTime
                | Class::TemporalPlainYearMonth
                | Class::TemporalPlainMonthDay
                | Class::TemporalZonedDateTime
        )
}

/// `IsPartialTemporalObject`: rejects non-objects, Temporal instances, and objects with `calendar` or `timeZone`.
pub(crate) fn check_partial_object<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<(), Halt> {
    if !cx.is_object(val) || is_temporal_object(cx, val) {
        return Err(cx.type_error("Argument must be a plain property bag object"));
    }
    if !cx.is_undefined(cx.get_named(val, "calendar")?) {
        return Err(cx.type_error("calendar property is not allowed in with()"));
    }
    if !cx.is_undefined(cx.get_named(val, "timeZone")?) {
        return Err(cx.type_error("timeZone property is not allowed in with()"));
    }
    Ok(())
}

pub(crate) fn calendar_has_eras(cal: &Calendar) -> bool {
    !matches!(cal.identifier(), "iso8601" | "chinese" | "dangi")
}

pub(crate) fn to_i32_trunc<S: Store>(cx: &Scope<'_, S>, val: Local, name: &str) -> Result<i32, Halt> {
    let n = cx.to_number(val)?;
    if !n.is_finite() {
        return Err(cx.range_error(&format!("{name} must be finite")));
    }
    let t = n.trunc();
    if t < i32::MIN as f64 || t > i32::MAX as f64 {
        return Err(cx.range_error(&format!("{name} out of range")));
    }
    Ok(t as i32)
}

pub(crate) fn to_u8_pos<S: Store>(cx: &Scope<'_, S>, val: Local, name: &str) -> Result<u8, Halt> {
    let n = to_i32_trunc(cx, val, name)?;
    if n < 1 {
        return Err(cx.range_error(&format!("{name} must be positive")));
    }
    Ok(u8::try_from(n).unwrap_or(u8::MAX))
}

pub(crate) fn to_u8_nonneg<S: Store>(cx: &Scope<'_, S>, val: Local, name: &str) -> Result<u8, Halt> {
    let n = to_i32_trunc(cx, val, name)?;
    if n < 0 {
        return Err(cx.range_error(&format!("{name} must be non-negative")));
    }
    Ok(u8::try_from(n).unwrap_or(u8::MAX))
}

pub(crate) fn to_u16_nonneg<S: Store>(cx: &Scope<'_, S>, val: Local, name: &str) -> Result<u16, Halt> {
    let n = to_i32_trunc(cx, val, name)?;
    if n < 0 {
        return Err(cx.range_error(&format!("{name} must be non-negative")));
    }
    Ok(u16::try_from(n).unwrap_or(u16::MAX))
}

/// Strict bare calendar ID parser for Temporal constructors (`new PlainDate(..., cal)`).
pub(crate) fn parse_calendar_id<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<Calendar, Halt> {
    if cx.is_undefined(val) {
        return Ok(Calendar::ISO);
    }
    if !cx.is_string(val) {
        return Err(cx.type_error("Calendar ID must be a string"));
    }
    let s = String::from_utf16(&cx.units(val)).map_err(|_| cx.range_error("Invalid calendar"))?;
    Calendar::try_from_utf8(s.as_bytes()).map_err(|e| to_halt(cx, e))
}

/// `ToTemporalCalendarIdentifier` (accepts Temporal objects, bare calendar IDs, and ISO strings).
pub(crate) fn parse_calendar<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<Calendar, Halt> {
    if cx.is_undefined(val) {
        return Ok(Calendar::ISO);
    }
    if cx.is_object(val) {
        match cx.class(val) {
            Class::TemporalPlainDate => {
                return Ok(get_temporal::<S, PlainDate>(cx, val, Class::TemporalPlainDate, "Temporal.PlainDate")?.calendar().clone());
            }
            Class::TemporalPlainDateTime => {
                return Ok(get_temporal::<S, PlainDateTime>(cx, val, Class::TemporalPlainDateTime, "Temporal.PlainDateTime")?.calendar().clone());
            }
            Class::TemporalPlainYearMonth => {
                return Ok(get_temporal::<S, PlainYearMonth>(cx, val, Class::TemporalPlainYearMonth, "Temporal.PlainYearMonth")?.calendar().clone());
            }
            Class::TemporalPlainMonthDay => {
                return Ok(get_temporal::<S, PlainMonthDay>(cx, val, Class::TemporalPlainMonthDay, "Temporal.PlainMonthDay")?.calendar().clone());
            }
            Class::TemporalZonedDateTime => {
                return Ok(get_temporal::<S, ZonedDateTime>(cx, val, Class::TemporalZonedDateTime, "Temporal.ZonedDateTime")?.calendar().clone());
            }
            _ => return Err(cx.type_error("Calendar must be a string or Temporal object")),
        }
    }
    if !cx.is_string(val) {
        return Err(cx.type_error("Calendar must be a string"));
    }
    let s = String::from_utf16(&cx.units(val)).map_err(|_| cx.range_error("Invalid calendar"))?;
    Calendar::from_str(&s).map_err(|e| to_halt(cx, e))
}

pub(crate) fn read_calendar_opt<S: Store>(cx: &Scope<'_, S>, obj: Local) -> Result<Calendar, Halt> {
    let v = cx.get_named(obj, "calendar")?;
    parse_calendar(cx, v)
}

fn read_era<S: Store>(cx: &Scope<'_, S>, obj: Local) -> Result<Option<TinyAsciiStr<19>>, Halt> {
    let v = cx.get_named(obj, "era")?;
    if cx.is_undefined(v) {
        return Ok(None);
    }
    if !cx.is_string(v) {
        return Err(cx.type_error("era must be a string"));
    }
    let s = String::from_utf16(&cx.units(v)).map_err(|_| cx.range_error("Invalid era"))?;
    TinyAsciiStr::<19>::try_from_str(&s)
        .map(Some)
        .map_err(|_| cx.range_error("Invalid era"))
}

fn read_month_code<S: Store>(cx: &Scope<'_, S>, obj: Local) -> Result<Option<MonthCode>, Halt> {
    let v = cx.get_named(obj, "monthCode")?;
    if cx.is_undefined(v) {
        return Ok(None);
    }
    if !cx.is_string(v) {
        return Err(cx.type_error("monthCode must be a string"));
    }
    let s = String::from_utf16(&cx.units(v)).map_err(|_| cx.range_error("Invalid monthCode"))?;
    MonthCode::try_from_utf8(s.as_bytes()).map(Some).map_err(|e| to_halt(cx, e))
}

pub(crate) fn read_utc_offset<S: Store>(cx: &Scope<'_, S>, obj: Local) -> Result<Option<UtcOffset>, Halt> {
    let v = cx.get_named(obj, "offset")?;
    if cx.is_undefined(v) {
        return Ok(None);
    }
    if !cx.is_string(v) {
        return Err(cx.type_error("offset must be a string"));
    }
    let s = String::from_utf16(&cx.units(v)).map_err(|_| cx.range_error("Invalid offset"))?;
    UtcOffset::from_utf8(s.as_bytes()).map(Some).map_err(|e| to_halt(cx, e))
}

fn read_opt_u8_pos<S: Store>(cx: &Scope<'_, S>, obj: Local, name: &str) -> Result<Option<u8>, Halt> {
    let v = cx.get_named(obj, name)?;
    if cx.is_undefined(v) { Ok(None) } else { to_u8_pos(cx, v, name).map(Some) }
}
fn read_opt_u8_nonneg<S: Store>(cx: &Scope<'_, S>, obj: Local, name: &str) -> Result<Option<u8>, Halt> {
    let v = cx.get_named(obj, name)?;
    if cx.is_undefined(v) { Ok(None) } else { to_u8_nonneg(cx, v, name).map(Some) }
}
fn read_opt_u16_nonneg<S: Store>(cx: &Scope<'_, S>, obj: Local, name: &str) -> Result<Option<u16>, Halt> {
    let v = cx.get_named(obj, name)?;
    if cx.is_undefined(v) { Ok(None) } else { to_u16_nonneg(cx, v, name).map(Some) }
}
fn read_opt_i32<S: Store>(cx: &Scope<'_, S>, obj: Local, name: &str) -> Result<Option<i32>, Halt> {
    let v = cx.get_named(obj, name)?;
    if cx.is_undefined(v) { Ok(None) } else { to_i32_trunc(cx, v, name).map(Some) }
}

pub(crate) fn read_calendar_fields<S: Store>(
    cx: &Scope<'_, S>,
    obj: Local,
    cal: &Calendar,
) -> Result<CalendarFields, Halt> {
    let mut f = CalendarFields::new();
    f.day = read_opt_u8_pos(cx, obj, "day")?;
    if calendar_has_eras(cal) {
        f.era = read_era(cx, obj)?;
        f.era_year = read_opt_i32(cx, obj, "eraYear")?;
    }
    f.month = read_opt_u8_pos(cx, obj, "month")?;
    f.month_code = read_month_code(cx, obj)?;
    f.year = read_opt_i32(cx, obj, "year")?;
    Ok(f)
}

pub(crate) fn read_year_month_fields<S: Store>(
    cx: &Scope<'_, S>,
    obj: Local,
    cal: &Calendar,
) -> Result<YearMonthCalendarFields, Halt> {
    let mut era = None;
    let mut era_year = None;
    if calendar_has_eras(cal) {
        era = read_era(cx, obj)?;
        era_year = read_opt_i32(cx, obj, "eraYear")?;
    }
    let month = read_opt_u8_pos(cx, obj, "month")?;
    let month_code = read_month_code(cx, obj)?;
    let year = read_opt_i32(cx, obj, "year")?;
    Ok(YearMonthCalendarFields { year, month, month_code, era, era_year })
}

pub(crate) fn read_partial_time<S: Store>(cx: &Scope<'_, S>, obj: Local) -> Result<PartialTime, Halt> {
    let mut t = PartialTime::new();
    t.hour = read_opt_u8_nonneg(cx, obj, "hour")?;
    t.microsecond = read_opt_u16_nonneg(cx, obj, "microsecond")?;
    t.millisecond = read_opt_u16_nonneg(cx, obj, "millisecond")?;
    t.minute = read_opt_u8_nonneg(cx, obj, "minute")?;
    t.nanosecond = read_opt_u16_nonneg(cx, obj, "nanosecond")?;
    t.second = read_opt_u8_nonneg(cx, obj, "second")?;
    Ok(t)
}

/// Reads `DateTimeFields` in exact ECMA-262 alphabetical order.
pub(crate) fn read_date_time_fields<S: Store>(
    cx: &Scope<'_, S>,
    obj: Local,
    cal: &Calendar,
) -> Result<DateTimeFields, Halt> {
    let mut cf = CalendarFields::new();
    let mut t = PartialTime::new();
    cf.day = read_opt_u8_pos(cx, obj, "day")?;
    if calendar_has_eras(cal) {
        cf.era = read_era(cx, obj)?;
        cf.era_year = read_opt_i32(cx, obj, "eraYear")?;
    }
    t.hour = read_opt_u8_nonneg(cx, obj, "hour")?;
    t.microsecond = read_opt_u16_nonneg(cx, obj, "microsecond")?;
    t.millisecond = read_opt_u16_nonneg(cx, obj, "millisecond")?;
    t.minute = read_opt_u8_nonneg(cx, obj, "minute")?;
    cf.month = read_opt_u8_pos(cx, obj, "month")?;
    cf.month_code = read_month_code(cx, obj)?;
    t.nanosecond = read_opt_u16_nonneg(cx, obj, "nanosecond")?;
    t.second = read_opt_u8_nonneg(cx, obj, "second")?;
    cf.year = read_opt_i32(cx, obj, "year")?;
    Ok(DateTimeFields { calendar_fields: cf, time: t })
}

/// Reads `ZonedDateTimeFields` (and optional `timeZone`) in exact ECMA-262 alphabetical order.
pub(crate) fn read_zoned_fields<S: Store>(
    cx: &Scope<'_, S>,
    obj: Local,
    cal: &Calendar,
    read_tz: bool,
) -> Result<(ZonedDateTimeFields, Option<TimeZone>), Halt> {
    let mut cf = CalendarFields::new();
    let mut t = PartialTime::new();
    cf.day = read_opt_u8_pos(cx, obj, "day")?;
    if calendar_has_eras(cal) {
        cf.era = read_era(cx, obj)?;
        cf.era_year = read_opt_i32(cx, obj, "eraYear")?;
    }
    t.hour = read_opt_u8_nonneg(cx, obj, "hour")?;
    t.microsecond = read_opt_u16_nonneg(cx, obj, "microsecond")?;
    t.millisecond = read_opt_u16_nonneg(cx, obj, "millisecond")?;
    t.minute = read_opt_u8_nonneg(cx, obj, "minute")?;
    cf.month = read_opt_u8_pos(cx, obj, "month")?;
    cf.month_code = read_month_code(cx, obj)?;
    t.nanosecond = read_opt_u16_nonneg(cx, obj, "nanosecond")?;
    let offset = read_utc_offset(cx, obj)?;
    t.second = read_opt_u8_nonneg(cx, obj, "second")?;
    let tz = if read_tz {
        let tz_val = cx.get_named(obj, "timeZone")?;
        if cx.is_undefined(tz_val) { None } else { Some(parse_time_zone(cx, tz_val)?) }
    } else {
        None
    };
    cf.year = read_opt_i32(cx, obj, "year")?;
    Ok((ZonedDateTimeFields { calendar_fields: cf, time: t, offset }, tz))
}
