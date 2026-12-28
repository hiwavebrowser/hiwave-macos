//! Shared option and coercion helpers for `Temporal` built-ins.
use super::{get_temporal, to_halt, tz_provider};
use sg_vm::{Class, Halt, Local, Scope, Store};
use std::str::FromStr;
use temporal_rs::options::{
    DifferenceSettings, RelativeTo, RoundingIncrement, RoundingMode, RoundingOptions,
    ToStringRoundingOptions, Unit,
};
use temporal_rs::parsers::Precision;
use temporal_rs::partial::PartialDuration;
use temporal_rs::{Duration, PlainDate, TimeZone, ZonedDateTime};

pub(crate) fn get_options_object<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    val: Local<'s>,
) -> Result<Option<Local<'s>>, Halt> {
    if cx.is_undefined(val) {
        Ok(None)
    } else if cx.is_object(val) {
        Ok(Some(val))
    } else {
        Err(cx.type_error("Temporal options must be an object"))
    }
}

pub(crate) fn get_string_opt<S: Store, T: FromStr>(
    cx: &Scope<'_, S>,
    opts: Option<Local>,
    name: &str,
) -> Result<Option<T>, Halt> {
    let Some(obj) = opts else { return Ok(None) };
    let v = cx.get_named(obj, name)?;
    if cx.is_undefined(v) {
        return Ok(None);
    }
    let text = String::from_utf16(&cx.to_units(v)?)
        .map_err(|_| cx.range_error(&format!("Invalid value for {name}")))?;
    T::from_str(&text)
        .map(Some)
        .map_err(|_| cx.range_error(&format!("Invalid value '{text}' for {name}")))
}

pub(crate) fn get_rounding_increment<S: Store>(
    cx: &Scope<'_, S>,
    opts: Option<Local>,
) -> Result<Option<RoundingIncrement>, Halt> {
    let Some(obj) = opts else { return Ok(None) };
    let v = cx.get_named(obj, "roundingIncrement")?;
    if cx.is_undefined(v) {
        return Ok(None);
    }
    let n = cx.to_number(v)?;
    RoundingIncrement::try_from(n).map(Some).map_err(|e| to_halt(cx, e))
}

pub(crate) fn get_difference_settings<S: Store>(
    cx: &Scope<'_, S>,
    val: Local,
) -> Result<DifferenceSettings, Halt> {
    let opts = get_options_object(cx, val)?;
    let mut settings = DifferenceSettings::default();
    settings.largest_unit = get_string_opt::<S, Unit>(cx, opts, "largestUnit")?;
    settings.increment = get_rounding_increment(cx, opts)?;
    settings.rounding_mode = get_string_opt::<S, RoundingMode>(cx, opts, "roundingMode")?;
    settings.smallest_unit = get_string_opt::<S, Unit>(cx, opts, "smallestUnit")?;
    Ok(settings)
}

pub(crate) fn get_rounding_options<S: Store>(
    cx: &Scope<'_, S>,
    round_to: Local,
    allow_largest: bool,
) -> Result<(RoundingOptions, Option<RelativeTo>), Halt> {
    if cx.is_undefined(round_to) {
        return Err(cx.type_error("roundTo argument is required"));
    }
    if cx.is_string(round_to) {
        let s = String::from_utf16(&cx.units(round_to))
            .map_err(|_| cx.range_error("Invalid rounding unit"))?;
        let unit = Unit::from_str(&s).map_err(|_| cx.range_error("Invalid rounding unit"))?;
        let mut opts = RoundingOptions::default();
        opts.smallest_unit = Some(unit);
        return Ok((opts, None));
    }
    let opts = get_options_object(cx, round_to)?;
    let mut ro = RoundingOptions::default();
    if allow_largest {
        ro.largest_unit = get_string_opt::<S, Unit>(cx, opts, "largestUnit")?;
    }
    let relative_to = if allow_largest {
        get_relative_to(cx, opts)?
    } else {
        None
    };
    ro.increment = get_rounding_increment(cx, opts)?;
    ro.rounding_mode = get_string_opt::<S, RoundingMode>(cx, opts, "roundingMode")?;
    ro.smallest_unit = get_string_opt::<S, Unit>(cx, opts, "smallestUnit")?;
    Ok((ro, relative_to))
}

pub(crate) fn read_fractional_second_digits<S: Store>(
    cx: &Scope<'_, S>,
    opts: Option<Local>,
) -> Result<Precision, Halt> {
    let Some(obj) = opts else { return Ok(Precision::Auto) };
    let v = cx.get_named(obj, "fractionalSecondDigits")?;
    if cx.is_undefined(v) {
        return Ok(Precision::Auto);
    }
    if !matches!(cx.kind(v), sg_vm::Kind::Int32 | sg_vm::Kind::Double) {
        let s = String::from_utf16(&cx.to_units(v)?)
            .map_err(|_| cx.range_error("Invalid fractionalSecondDigits"))?;
        if s == "auto" {
            return Ok(Precision::Auto);
        }
        return Err(cx.range_error("Invalid fractionalSecondDigits"));
    }
    let n = cx.to_number(v)?;
    if !n.is_finite() {
        return Err(cx.range_error("fractionalSecondDigits must be finite"));
    }
    let f = n.floor();
    if !(0.0..=9.0).contains(&f) {
        return Err(cx.range_error("fractionalSecondDigits out of range"));
    }
    Ok(Precision::Digit(f as u8))
}

pub(crate) fn get_to_string_rounding_options<S: Store>(
    cx: &Scope<'_, S>,
    opts: Option<Local>,
) -> Result<ToStringRoundingOptions, Halt> {
    let precision = read_fractional_second_digits(cx, opts)?;
    let rounding_mode = get_string_opt::<S, RoundingMode>(cx, opts, "roundingMode")?;
    let smallest_unit = get_string_opt::<S, Unit>(cx, opts, "smallestUnit")?;
    Ok(ToStringRoundingOptions { precision, smallest_unit, rounding_mode })
}

pub(crate) fn parse_time_zone<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<TimeZone, Halt> {
    if cx.is_object(val) && cx.class(val) == Class::TemporalZonedDateTime {
        let zdt: ZonedDateTime = get_temporal(cx, val, Class::TemporalZonedDateTime, "Temporal.ZonedDateTime")?;
        return Ok(zdt.time_zone().clone());
    }
    if !cx.is_string(val) {
        return Err(cx.type_error("Time zone must be a string or Temporal.ZonedDateTime"));
    }
    let s = String::from_utf16(&cx.units(val)).map_err(|_| cx.range_error("Invalid time zone"))?;
    let provider = tz_provider();
    TimeZone::try_from_str_with_provider(&s, &provider).map_err(|e| to_halt(cx, e))
}

pub(crate) fn get_relative_to<S: Store>(
    cx: &Scope<'_, S>,
    opts: Option<Local>,
) -> Result<Option<RelativeTo>, Halt> {
    let Some(obj) = opts else { return Ok(None) };
    let v = cx.get_named(obj, "relativeTo")?;
    if cx.is_undefined(v) {
        return Ok(None);
    }
    if cx.is_string(v) {
        let s = String::from_utf16(&cx.units(v)).map_err(|_| cx.range_error("Invalid relativeTo"))?;
        let provider = tz_provider();
        return RelativeTo::try_from_str_with_provider(&s, &provider)
            .map(Some)
            .map_err(|e| to_halt(cx, e));
    }
    if !cx.is_object(v) {
        return Err(cx.type_error("relativeTo must be a string or object"));
    }
    if cx.class(v) == Class::TemporalPlainDate {
        let pd: PlainDate = get_temporal(cx, v, Class::TemporalPlainDate, "Temporal.PlainDate")?;
        return Ok(Some(RelativeTo::PlainDate(pd)));
    }
    if cx.class(v) == Class::TemporalZonedDateTime {
        let zdt: ZonedDateTime = get_temporal(cx, v, Class::TemporalZonedDateTime, "Temporal.ZonedDateTime")?;
        return Ok(Some(RelativeTo::ZonedDateTime(zdt)));
    }
    if cx.class(v) == Class::TemporalPlainDateTime {
        let pdt: temporal_rs::PlainDateTime =
            get_temporal(cx, v, Class::TemporalPlainDateTime, "Temporal.PlainDateTime")?;
        return Ok(Some(RelativeTo::PlainDate(pdt.to_plain_date())));
    }
    let calendar = super::fields::read_calendar_opt(cx, v)?;
    let (zfields, tz) = super::fields::read_zoned_fields(cx, v, &calendar, true)?;
    if let Some(timezone) = tz {
        let provider = tz_provider();
        let partial = temporal_rs::partial::PartialZonedDateTime {
            fields: zfields,
            timezone: Some(timezone),
            calendar,
        };
        let zdt = ZonedDateTime::from_partial_with_provider(
            partial,
            Some(temporal_rs::options::Overflow::Constrain),
            Some(temporal_rs::options::Disambiguation::Compatible),
            Some(temporal_rs::options::OffsetDisambiguation::Reject),
            &provider,
        )
        .map_err(|e| to_halt(cx, e))?;
        return Ok(Some(RelativeTo::ZonedDateTime(zdt)));
    }
    let partial = temporal_rs::partial::PartialDate {
        calendar_fields: zfields.calendar_fields,
        calendar,
    };
    let pd = PlainDate::from_partial(partial, Some(temporal_rs::options::Overflow::Constrain))
        .map_err(|e| to_halt(cx, e))?;
    Ok(Some(RelativeTo::PlainDate(pd)))
}

pub(crate) fn to_i64_if_integral<S: Store>(cx: &Scope<'_, S>, val: Local, name: &str) -> Result<i64, Halt> {
    let n = cx.to_number(val)?;
    if !n.is_finite() || n.trunc() != n {
        return Err(cx.range_error(&format!("{name} must be an integer")));
    }
    if n < i64::MIN as f64 || n >= 9_223_372_036_854_775_808.0 {
        return Err(cx.range_error(&format!("{name} out of range")));
    }
    Ok(n as i64)
}

pub(crate) fn to_i128_if_integral<S: Store>(cx: &Scope<'_, S>, val: Local, name: &str) -> Result<i128, Halt> {
    let n = cx.to_number(val)?;
    if !n.is_finite() || n.trunc() != n {
        return Err(cx.range_error(&format!("{name} must be an integer")));
    }
    if n < i128::MIN as f64 || n >= 1.7014118346046923e38 {
        return Err(cx.range_error(&format!("{name} out of range")));
    }
    Ok(n as i128)
}

pub(crate) fn to_partial_duration<S: Store>(
    cx: &Scope<'_, S>,
    obj: Local,
) -> Result<PartialDuration, Halt> {
    let mut p = PartialDuration::default();
    let mut any = false;
    // Exact alphabetical order per Temporal ToTemporalPartialDurationRecord.
    let read_i64 = |name: &str, any: &mut bool| -> Result<Option<i64>, Halt> {
        let v = cx.get_named(obj, name)?;
        if cx.is_undefined(v) {
            return Ok(None);
        }
        *any = true;
        to_i64_if_integral(cx, v, name).map(Some)
    };
    let read_i128 = |name: &str, any: &mut bool| -> Result<Option<i128>, Halt> {
        let v = cx.get_named(obj, name)?;
        if cx.is_undefined(v) {
            return Ok(None);
        }
        *any = true;
        to_i128_if_integral(cx, v, name).map(Some)
    };
    p.days = read_i64("days", &mut any)?;
    p.hours = read_i64("hours", &mut any)?;
    p.microseconds = read_i128("microseconds", &mut any)?;
    p.milliseconds = read_i64("milliseconds", &mut any)?;
    p.minutes = read_i64("minutes", &mut any)?;
    p.months = read_i64("months", &mut any)?;
    p.nanoseconds = read_i128("nanoseconds", &mut any)?;
    p.seconds = read_i64("seconds", &mut any)?;
    p.weeks = read_i64("weeks", &mut any)?;
    p.years = read_i64("years", &mut any)?;
    if !any {
        return Err(cx.type_error("Duration object must define at least one duration property"));
    }
    Ok(p)
}

pub(crate) fn to_duration<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<Duration, Halt> {
    if cx.is_object(val) && cx.class(val) == Class::TemporalDuration {
        return get_temporal(cx, val, Class::TemporalDuration, "Temporal.Duration");
    }
    if cx.is_string(val) {
        let s = String::from_utf16(&cx.units(val)).map_err(|_| cx.range_error("Invalid duration string"))?;
        return Duration::from_utf8(s.as_bytes()).map_err(|e| to_halt(cx, e));
    }
    if !cx.is_object(val) {
        return Err(cx.type_error("Duration must be an object or string"));
    }
    let partial = to_partial_duration(cx, val)?;
    Duration::from_partial_duration(partial).map_err(|e| to_halt(cx, e))
}
