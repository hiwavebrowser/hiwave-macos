//! `ToDurationRecord`, ISO 8601 duration string parsing, and `IsValidDuration`.
use sg_vm::{Halt, Local, Scope, Store};

/// Validated duration values in canonical order:
/// `[years, months, weeks, days, hours, minutes, seconds, milliseconds, microseconds, nanoseconds]`.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct DurationRecord {
    pub values: [f64; 10],
    /// `-1` if negative, `0` if all zero, `1` if positive.
    pub sign: i8,
}

/// Property names in exact alphabetical order as required by ECMA-402 `ToDurationRecord`,
/// mapped to their index in `DurationRecord::values`.
const FIELDS_ALPHA: [(&str, usize); 10] = [
    ("days", 3),
    ("hours", 4),
    ("microseconds", 8),
    ("milliseconds", 7),
    ("minutes", 5),
    ("months", 1),
    ("nanoseconds", 9),
    ("seconds", 6),
    ("weeks", 2),
    ("years", 0),
];

pub(super) fn to_duration_record<S: Store>(cx: &Scope<'_, S>, input: Local) -> Result<DurationRecord, Halt> {
    if cx.is_object(input) && cx.class(input) == sg_vm::Class::TemporalDuration {
        if let Some(Some(dur)) = cx.with_host_data(input, |a| a.downcast_ref::<temporal_rs::Duration>().cloned()) {
            let values = [
                dur.years() as f64,
                dur.months() as f64,
                dur.weeks() as f64,
                dur.days() as f64,
                dur.hours() as f64,
                dur.minutes() as f64,
                dur.seconds() as f64,
                dur.milliseconds() as f64,
                dur.microseconds() as f64,
                dur.nanoseconds() as f64,
            ];
            return validate(cx, values);
        }
    }
    if cx.is_string(input) {
        let units = cx.units(input);
        let text = String::from_utf16(&units).map_err(|_| cx.range_error("Invalid duration string"))?;
        let values = parse_iso_duration(&text).ok_or_else(|| cx.range_error("Invalid duration string"))?;
        return validate(cx, values);
    }
    if !cx.is_object(input) {
        return Err(cx.type_error("Duration must be an object or string"));
    }
    let mut values = [0.0f64; 10];
    let mut any = false;
    for (name, idx) in FIELDS_ALPHA {
        let v = cx.get_named(input, name)?;
        if !cx.is_undefined(v) {
            any = true;
            let n = cx.to_number(v)?;
            if !n.is_finite() || n.trunc() != n {
                return Err(cx.range_error(&format!("Invalid duration value for {name}")));
            }
            values[idx] = if n == 0.0 { 0.0 } else { n };
        }
    }
    if !any {
        return Err(cx.type_error("Duration object must have at least one defined duration property"));
    }
    validate(cx, values)
}

fn validate<S: Store>(cx: &Scope<'_, S>, values: [f64; 10]) -> Result<DurationRecord, Halt> {
    let mut sign = 0i8;
    for v in values {
        if v < 0.0 {
            if sign > 0 {
                return Err(cx.range_error("Mixed signs in duration"));
            }
            sign = -1;
        } else if v > 0.0 {
            if sign < 0 {
                return Err(cx.range_error("Mixed signs in duration"));
            }
            sign = 1;
        }
    }
    const MAX_DATE: f64 = 4_294_967_296.0; // 2^32
    if values[0].abs() >= MAX_DATE || values[1].abs() >= MAX_DATE || values[2].abs() >= MAX_DATE {
        return Err(cx.range_error("Duration date field out of range"));
    }
    // Check |normalizedTimeSeconds| < 2^53 using exact i128 nanosecond accumulation.
    let limit_ns: i128 = (1i128 << 53) * 1_000_000_000;
    let scales: [(usize, i128); 7] = [
        (3, 86_400_000_000_000),
        (4, 3_600_000_000_000),
        (5, 60_000_000_000),
        (6, 1_000_000_000),
        (7, 1_000_000),
        (8, 1_000),
        (9, 1),
    ];
    let mut total_ns: i128 = 0;
    for (idx, scale) in scales {
        let a = values[idx].abs();
        if a > (limit_ns / scale) as f64 + 1.0 {
            return Err(cx.range_error("Duration time fields out of range"));
        }
        let term = (a as i128).checked_mul(scale).ok_or_else(|| cx.range_error("Duration out of range"))?;
        total_ns = total_ns.checked_add(term).ok_or_else(|| cx.range_error("Duration out of range"))?;
        if total_ns >= limit_ns {
            return Err(cx.range_error("Duration time fields out of range"));
        }
    }
    Ok(DurationRecord { values, sign })
}

/// Parses an ISO 8601 duration string per Temporal / ECMA-402 `ParseTemporalDurationString`.
fn parse_iso_duration(input: &str) -> Option<[f64; 10]> {
    let mut s = input;
    let sign = if let Some(rest) = s.strip_prefix('+') {
        s = rest;
        1.0
    } else if let Some(rest) = s.strip_prefix('-').or_else(|| s.strip_prefix('\u{2212}')) {
        s = rest;
        -1.0
    } else {
        1.0
    };
    let b = s.as_bytes();
    if b.is_empty() || !matches!(b[0], b'P' | b'p') {
        return None;
    }
    let mut i = 1usize;
    let mut values = [0.0f64; 10];
    let mut any = false;
    let mut in_time = false;
    let mut time_any = false;
    let mut min_date_rank = 0u8;
    let mut min_time_rank = 0u8;
    let mut had_frac = false;

    while i < b.len() {
        if matches!(b[i], b'T' | b't') {
            if in_time {
                return None;
            }
            in_time = true;
            i += 1;
            continue;
        }
        if had_frac {
            return None;
        }
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == start || i >= b.len() {
            return None;
        }
        let int_str = &s[start..i];
        let mut frac_ns: u64 = 0;
        let mut has_frac = false;
        if matches!(b[i], b'.' | b',') {
            has_frac = true;
            i += 1;
            let fstart = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            let flen = i - fstart;
            if flen == 0 || flen > 9 || i >= b.len() {
                return None;
            }
            let mut fval: u64 = s[fstart..i].parse().ok()?;
            for _ in flen..9 {
                fval *= 10;
            }
            frac_ns = fval;
            had_frac = true;
        }
        let desig = b[i].to_ascii_uppercase();
        i += 1;
        let whole: f64 = int_str.parse().ok()?;
        if !whole.is_finite() {
            return None;
        }
        any = true;
        if !in_time {
            if has_frac {
                return None;
            }
            let (idx, rank) = match desig {
                b'Y' => (0, 1),
                b'M' => (1, 2),
                b'W' => (2, 3),
                b'D' => (3, 4),
                _ => return None,
            };
            if rank <= min_date_rank {
                return None;
            }
            min_date_rank = rank;
            values[idx] = whole * sign;
        } else {
            time_any = true;
            let rank = match desig {
                b'H' => 1,
                b'M' => 2,
                b'S' => 3,
                _ => return None,
            };
            if rank <= min_time_rank {
                return None;
            }
            min_time_rank = rank;
            match desig {
                b'H' => {
                    values[4] = whole * sign;
                    if has_frac {
                        let total_ns = u128::from(frac_ns) * 3_600;
                        fill_sub_hours(&mut values, total_ns, sign);
                    }
                }
                b'M' => {
                    values[5] = whole * sign;
                    if has_frac {
                        let total_ns = u128::from(frac_ns) * 60;
                        fill_sub_minutes(&mut values, total_ns, sign);
                    }
                }
                b'S' => {
                    values[6] = whole * sign;
                    if has_frac {
                        fill_sub_seconds(&mut values, u128::from(frac_ns), sign);
                    }
                }
                _ => return None,
            }
        }
    }
    if !any || (in_time && !time_any) {
        return None;
    }
    Some(values)
}

fn fill_sub_hours(values: &mut [f64; 10], total_ns: u128, sign: f64) {
    let min = total_ns / 60_000_000_000;
    let rem = total_ns % 60_000_000_000;
    values[5] = (min as f64) * sign;
    fill_sub_minutes(values, rem, sign);
}

fn fill_sub_minutes(values: &mut [f64; 10], total_ns: u128, sign: f64) {
    let sec = total_ns / 1_000_000_000;
    let rem = total_ns % 1_000_000_000;
    values[6] = (sec as f64) * sign;
    fill_sub_seconds(values, rem, sign);
}

fn fill_sub_seconds(values: &mut [f64; 10], total_ns: u128, sign: f64) {
    values[7] = ((total_ns / 1_000_000) as f64) * sign;
    values[8] = (((total_ns / 1_000) % 1_000) as f64) * sign;
    values[9] = ((total_ns % 1_000) as f64) * sign;
}
