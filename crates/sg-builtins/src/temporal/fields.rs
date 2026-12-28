//! Shared field-bag and calendar/time parsing helpers for `Temporal`.
use super::{get_temporal, to_halt};
use sg_vm::{Class, Halt, Local, Scope, Store};
use temporal_rs::fields::{CalendarFields, YearMonthCalendarFields};
use temporal_rs::partial::PartialTime;
use temporal_rs::{Calendar, MonthCode, PlainDate, PlainDateTime, PlainMonthDay, PlainYearMonth, TinyAsciiStr, UtcOffset, ZonedDateTime};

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
    Calendar::try_from_utf8(s.as_bytes()).map_err(|e| to_halt(cx, e))
}

pub(crate) fn read_calendar_opt<S: Store>(cx: &Scope<'_, S>, obj: Local) -> Result<Calendar, Halt> {
    let v = cx.get_named(obj, "calendar")?;
    parse_calendar(cx, v)
}

pub(crate) fn read_calendar_fields<S: Store>(
    cx: &Scope<'_, S>,
    obj: Local,
) -> Result<CalendarFields, Halt> {
    let mut f = CalendarFields::new();
    let v = cx.get_named(obj, "day")?;
    if !cx.is_undefined(v) {
        f.day = Some(to_u8_pos(cx, v, "day")?);
    }
    let v = cx.get_named(obj, "era")?;
    if !cx.is_undefined(v) {
        let s = String::from_utf16(&cx.to_units(v)?).map_err(|_| cx.range_error("Invalid era"))?;
        f.era = Some(TinyAsciiStr::<19>::try_from_str(&s).map_err(|_| cx.range_error("Invalid era"))?);
    }
    let v = cx.get_named(obj, "eraYear")?;
    if !cx.is_undefined(v) {
        f.era_year = Some(to_i32_trunc(cx, v, "eraYear")?);
    }
    let v = cx.get_named(obj, "month")?;
    if !cx.is_undefined(v) {
        f.month = Some(to_u8_pos(cx, v, "month")?);
    }
    let v = cx.get_named(obj, "monthCode")?;
    if !cx.is_undefined(v) {
        let s = String::from_utf16(&cx.to_units(v)?).map_err(|_| cx.range_error("Invalid monthCode"))?;
        f.month_code = Some(MonthCode::try_from_utf8(s.as_bytes()).map_err(|e| to_halt(cx, e))?);
    }
    let v = cx.get_named(obj, "year")?;
    if !cx.is_undefined(v) {
        f.year = Some(to_i32_trunc(cx, v, "year")?);
    }
    Ok(f)
}

pub(crate) fn read_year_month_fields<S: Store>(
    cx: &Scope<'_, S>,
    obj: Local,
) -> Result<YearMonthCalendarFields, Halt> {
    let cf = read_calendar_fields(cx, obj)?;
    Ok(YearMonthCalendarFields {
        year: cf.year,
        month: cf.month,
        month_code: cf.month_code,
        era: cf.era,
        era_year: cf.era_year,
    })
}

pub(crate) fn read_partial_time<S: Store>(cx: &Scope<'_, S>, obj: Local) -> Result<PartialTime, Halt> {
    let mut t = PartialTime::new();
    let v = cx.get_named(obj, "hour")?;
    if !cx.is_undefined(v) {
        t.hour = Some(to_u8_nonneg(cx, v, "hour")?);
    }
    let v = cx.get_named(obj, "microsecond")?;
    if !cx.is_undefined(v) {
        t.microsecond = Some(to_u16_nonneg(cx, v, "microsecond")?);
    }
    let v = cx.get_named(obj, "millisecond")?;
    if !cx.is_undefined(v) {
        t.millisecond = Some(to_u16_nonneg(cx, v, "millisecond")?);
    }
    let v = cx.get_named(obj, "minute")?;
    if !cx.is_undefined(v) {
        t.minute = Some(to_u8_nonneg(cx, v, "minute")?);
    }
    let v = cx.get_named(obj, "nanosecond")?;
    if !cx.is_undefined(v) {
        t.nanosecond = Some(to_u16_nonneg(cx, v, "nanosecond")?);
    }
    let v = cx.get_named(obj, "second")?;
    if !cx.is_undefined(v) {
        t.second = Some(to_u8_nonneg(cx, v, "second")?);
    }
    Ok(t)
}

pub(crate) fn read_utc_offset<S: Store>(cx: &Scope<'_, S>, obj: Local) -> Result<Option<UtcOffset>, Halt> {
    let v = cx.get_named(obj, "offset")?;
    if cx.is_undefined(v) {
        return Ok(None);
    }
    let s = String::from_utf16(&cx.to_units(v)?).map_err(|_| cx.range_error("Invalid offset"))?;
    UtcOffset::from_utf8(s.as_bytes()).map(Some).map_err(|e| to_halt(cx, e))
}
