//! `Date`: a time as a number of milliseconds since 1970 began in UTC, which slot 0 holds; NaN is no time.
//!
//! The clock and the local time zone are the host's ([`Scope::now`], [`Scope::zone`]); without a zone what is local
//! stops the program. What depends on a language's way of writing dates (`toLocaleString` and its two relatives) is
//! not built, nor is `toTemporalInstant`.
mod calendar;
mod parse;

use crate::{built, constructor, create_from, is_absent, kept, lacking, link, members, Out};
use calendar::{day_number, is_leap, weekday, year_month_day, DAY};
use sg_vm::{intrinsic, names, Args, Attrs, Class, Halt, Hint, Key, Kind, Local, Scope, Side, Store};

/// The furthest a time can be from 1970, either way.
const FURTHEST: f64 = 8.64e15;
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    cx.keep(kept::DATE, proto);
    let statics = [built("now", 0, now::<S>), built("parse", 1, parse::<S>), built("UTC", 7, utc::<S>)];
    let date = constructor(&cx, "Date", 7, construct::<S>, proto, &statics)?;
    link(&cx, proto, date)?;
    members(
        &cx,
        proto,
        &[
            built("toString", 0, to_string::<S>),
            built("toDateString", 0, to_date_string::<S>),
            built("toTimeString", 0, to_time_string::<S>),
            built("toISOString", 0, to_iso_string::<S>),
            built("toUTCString", 0, to_utc_string::<S>),
        ],
    )?;
    // One function under two names.
    cx.define(proto, cx.key("toGMTString")?, cx.get(proto, cx.key("toUTCString")?)?, Attrs::HIDDEN)?;
    members(
        &cx,
        proto,
        &[
            built("getDate", 0, get::<DATE, true, S>),
            built("setDate", 1, set::<DATE, 1, true, S>),
            built("getDay", 0, get::<WEEKDAY, true, S>),
            built("getFullYear", 0, get::<YEAR, true, S>),
            built("setFullYear", 3, set::<YEAR, 3, true, S>),
            built("getHours", 0, get::<HOURS, true, S>),
            built("setHours", 4, set::<HOURS, 4, true, S>),
            built("getMilliseconds", 0, get::<MS, true, S>),
            built("setMilliseconds", 1, set::<MS, 1, true, S>),
            built("getMinutes", 0, get::<MINUTES, true, S>),
            built("setMinutes", 3, set::<MINUTES, 3, true, S>),
            built("getMonth", 0, get::<MONTH, true, S>),
            built("setMonth", 2, set::<MONTH, 2, true, S>),
            built("getSeconds", 0, get::<SECONDS, true, S>),
            built("setSeconds", 2, set::<SECONDS, 2, true, S>),
            built("getTime", 0, get_time::<S>),
            built("setTime", 1, set_time::<S>),
            built("getTimezoneOffset", 0, get_timezone_offset::<S>),
            built("getUTCDate", 0, get::<DATE, false, S>),
            built("setUTCDate", 1, set::<DATE, 1, false, S>),
            built("getUTCDay", 0, get::<WEEKDAY, false, S>),
            built("getUTCFullYear", 0, get::<YEAR, false, S>),
            built("setUTCFullYear", 3, set::<YEAR, 3, false, S>),
            built("getUTCHours", 0, get::<HOURS, false, S>),
            built("setUTCHours", 4, set::<HOURS, 4, false, S>),
            built("getUTCMilliseconds", 0, get::<MS, false, S>),
            built("setUTCMilliseconds", 1, set::<MS, 1, false, S>),
            built("getUTCMinutes", 0, get::<MINUTES, false, S>),
            built("setUTCMinutes", 3, set::<MINUTES, 3, false, S>),
            built("getUTCMonth", 0, get::<MONTH, false, S>),
            built("setUTCMonth", 2, set::<MONTH, 2, false, S>),
            built("getUTCSeconds", 0, get::<SECONDS, false, S>),
            built("setUTCSeconds", 2, set::<SECONDS, 2, false, S>),
            built("valueOf", 0, get_time::<S>),
            built("getYear", 0, get_year::<S>),
            built("setYear", 1, set_year::<S>),
            built("toJSON", 1, to_json::<S>),
            lacking("toLocaleString"),
            lacking("toLocaleDateString"),
            lacking("toLocaleTimeString"),
            lacking("toTemporalInstant"),
        ],
    )?;
    let to_primitive = cx.function("[Symbol.toPrimitive]", 1, to_primitive::<S>)?;
    cx.define(proto, Key::TO_PRIMITIVE, to_primitive, Attrs::CONFIGURABLE)
}

// ---- times and their parts ----

/// The parts of a time, by their place in [`Parts`].
const YEAR: usize = 0;
/// 0 for January.
const MONTH: usize = 1;
const DATE: usize = 2;
const HOURS: usize = 3;
const MINUTES: usize = 4;
const SECONDS: usize = 5;
const MS: usize = 6;
/// The day of the week, which only a getter asks for.
const WEEKDAY: usize = 7;

/// A year, a month, a date, hours, minutes, seconds and milliseconds: whole numbers when read from a time, any numbers
/// when a program gives them.
type Parts = [f64; 7];

/// One part of a time; a time is within `FURTHEST` and an offset of 1970, so all of this is exact.
fn part(ms: i64, what: usize) -> i64 {
    let (number, rest) = (ms.div_euclid(DAY), ms.rem_euclid(DAY));
    match what {
        YEAR => year_month_day(number).0,
        MONTH => year_month_day(number).1 - 1,
        DATE => year_month_day(number).2,
        HOURS => rest / 3_600_000,
        MINUTES => rest / 60_000 % 60,
        SECONDS => rest / 1000 % 60,
        MS => rest % 1000,
        _ => weekday(number),
    }
}

fn parts(ms: i64) -> Parts {
    let (year, month, date) = year_month_day(ms.div_euclid(DAY));
    [year, month - 1, date, part(ms, HOURS), part(ms, MINUTES), part(ms, SECONDS), part(ms, MS)].map(|part| part as f64)
}

/// `MakeDate(MakeDay(..), MakeTime(..))`: the steps and their order are the standard's, since numbers this large round.
fn made(parts: Parts) -> f64 {
    if parts.iter().any(|part| !part.is_finite()) {
        return f64::NAN;
    }
    // Chrome's own limits, also where the day would bring the time back within reach. They come before the rounding.
    if parts[YEAR].abs() > 1e6 || parts[MONTH].abs() > 1e7 {
        return f64::NAN;
    }
    let [year, month, date, hours, minutes, seconds, ms] = parts.map(f64::trunc);
    let months = year as i64 * 12 + month as i64;
    let year = months.div_euclid(12);
    let first = day_number(year, months.rem_euclid(12) + 1, 1) + astray(year);
    let day = first as f64 + date - 1.0;
    let time = hours * 3_600_000.0 + minutes * 60_000.0 + seconds * 1000.0 + ms;
    day * DAY as f64 + time
}

/// How many days Chrome's calendar is off in a year. No date is this early, but the first of a month can be, with a day
/// that leads back: the leap days before the year -399,998 are counted with quotients cut toward zero, not down.
fn astray(year: i64) -> i64 {
    let before = year - 1;
    if before >= -399_999 {
        return 0;
    }
    i64::from(before % 4 != 0) - i64::from(before % 100 != 0) + i64::from(before % 400 != 0)
}

/// `TimeClip`.
fn clip(time: f64) -> f64 {
    if time.abs() <= FURTHEST {
        time.trunc() + 0.0
    } else {
        f64::NAN
    }
}

/// A year as the constructor takes one: 0 to 99 are in the twentieth century.
fn full_year(year: f64) -> f64 {
    let whole = year.trunc();
    if (0.0..=99.0).contains(&whole) {
        whole + 1900.0
    } else {
        year
    }
}

/// What the local clock shows at `time`, which is a valid one.
fn to_local<S: Store>(cx: &Scope<'_, S>, time: f64) -> Result<i64, Halt> {
    let time = time as i64;
    Ok(time + cx.zone(time, Side::Utc, |zone| i64::from(zone.offset))?)
}

/// The time at which the local clock shows `local`, not yet clipped.
fn from_local<S: Store>(cx: &Scope<'_, S>, local: f64) -> Result<f64, Halt> {
    // No clock is a day off UTC.
    if local.is_nan() || local.abs() > FURTHEST + DAY as f64 {
        return Ok(f64::NAN);
    }
    let at = local.trunc() as i64;
    Ok((at - cx.zone(at, Side::Local, |zone| i64::from(zone.offset))?) as f64)
}

fn from_parts<S: Store>(cx: &Scope<'_, S>, parts: Parts, local: bool) -> Result<f64, Halt> {
    let time = made(parts);
    Ok(clip(if local { from_local(cx, time)? } else { time }))
}

/// The time a date object holds, or `None` for any other value.
fn held<S: Store>(cx: &Scope<'_, S>, value: Local) -> Result<Option<f64>, Halt> {
    if cx.is_object(value) && cx.class(value) == Class::Date {
        let scope = cx.child();
        return Ok(Some(scope.to_number(scope.slot(value, 0)?)?));
    }
    Ok(None)
}

/// Makes the date object `date` hold `time`, and returns it.
fn hold<'s, S: Store>(cx: &'s Scope<'_, S>, date: Local, time: f64) -> Out<'s> {
    let time = cx.number(time);
    cx.set_slot(date, 0, time);
    Ok(time)
}

// ---- the constructor and its functions ----

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        let time = clip(cx.now()?);
        return cx.string(&text(cx, time, true, true)?);
    }
    let time = match args.len() {
        0 => clip(cx.now()?),
        1 => {
            let value = args.get(0);
            match held(cx, value)? {
                Some(time) => time,
                None => {
                    let value = cx.to_primitive(value, Hint::Default)?;
                    if cx.is_string(value) {
                        parsed(cx, &cx.units(value))?
                    } else {
                        clip(cx.to_number(value)?)
                    }
                }
            }
        }
        _ => from_parts(cx, given(cx, &args)?, true)?,
    };
    let date = create_from(cx, &args, kept::DATE, Class::Date, 1)?;
    hold(cx, date, time)?;
    Ok(date)
}

/// The arguments as parts, each converted in turn; those not given are the start of the year.
fn given<S: Store>(cx: &Scope<'_, S>, args: &Args) -> Result<Parts, Halt> {
    let mut parts = [f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    for (part, value) in parts.iter_mut().zip(args.iter()) {
        *part = cx.to_number(value)?;
    }
    parts[YEAR] = full_year(parts[YEAR]);
    Ok(parts)
}

fn parsed<S: Store>(cx: &Scope<'_, S>, text: &[u16]) -> Result<f64, Halt> {
    // The parser reads the text once.
    cx.charge(u32::try_from(text.len() / 16).unwrap_or(u32::MAX))?;
    Ok(match parse::parse(text) {
        None => f64::NAN,
        Some(time) if time.local => clip(from_local(cx, time.ms as f64)?),
        Some(time) => clip(time.ms as f64),
    })
}

fn now<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    Ok(cx.number(clip(cx.now()?)))
}

fn parse<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = cx.to_units(args.get(0))?;
    Ok(cx.number(parsed(cx, &text)?))
}

fn utc<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.number(from_parts(cx, given(cx, &args)?, false)?))
}

// ---- getters and setters ----

fn this_time<S: Store>(cx: &Scope<'_, S>, args: &Args) -> Result<f64, Halt> {
    held(cx, args.this())?.ok_or_else(|| cx.type_error("this is not a Date object."))
}

/// As [`this_time`], for the methods whose message names the method and what it was called on.
fn this_time_of<S: Store>(cx: &Scope<'_, S>, args: &Args, method: &str) -> Result<f64, Halt> {
    match held(cx, args.this())? {
        Some(time) => Ok(time),
        None => Err(incompatible(cx, args.this(), &format!("Date.prototype.{method}"))),
    }
}

fn get_time<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.number(this_time(cx, &args)?))
}

fn get<'s, const WHAT: usize, const LOCAL: bool, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let time = this_time(cx, &args)?;
    if time.is_nan() {
        return Ok(cx.number(time));
    }
    let shown = if LOCAL { to_local(cx, time)? } else { time as i64 };
    Ok(cx.number(part(shown, WHAT) as f64))
}

fn get_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let time = this_time_of(cx, &args, "getYear")?;
    if time.is_nan() {
        return Ok(cx.number(time));
    }
    Ok(cx.number((part(to_local(cx, time)?, YEAR) - 1900) as f64))
}

/// The minutes the local clock is behind UTC, without the seconds an old zone has.
fn get_timezone_offset<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let time = this_time(cx, &args)?;
    if time.is_nan() {
        return Ok(cx.number(time));
    }
    let ahead = to_local(cx, time)? - time as i64;
    Ok(cx.number((-ahead / 60_000) as f64))
}

/// The setters of the part `FIRST`, and of up to `COUNT - 1` parts after it when they are given.
fn set<'s, const FIRST: usize, const COUNT: usize, const LOCAL: bool, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let Some(mut time) = held(cx, args.this())? else {
        // The message wants the method's name, which is on the function.
        let name = cx.native_name(args.callee()).unwrap_or_default();
        return Err(incompatible(cx, args.this(), &format!("Date.prototype.{name}")));
    };
    let mut values = [0.0; COUNT];
    let count = args.len().clamp(1, COUNT);
    for (i, value) in values.iter_mut().enumerate().take(count) {
        *value = cx.to_number(args.get(i))?;
        // A conversion can change the date. What counts is the time before them all, and for a year the one after its own.
        if FIRST == YEAR && i == 0 {
            time = held(cx, args.this())?.unwrap_or(time);
        }
    }
    let mut now = if !time.is_nan() {
        parts(if LOCAL { to_local(cx, time)? } else { time as i64 })
    } else if FIRST == YEAR {
        // A year makes a date of no date: 1970 began.
        parts(0)
    } else {
        // What a conversion did to the object stays.
        return Ok(cx.number(f64::NAN));
    };
    now[FIRST..FIRST + count].copy_from_slice(&values[..count]);
    let time = from_parts(cx, now, LOCAL)?;
    hold(cx, args.this(), time)
}

fn set_time<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    this_time_of(cx, &args, "setTime")?;
    let time = clip(cx.to_number(args.get(0))?);
    hold(cx, args.this(), time)
}

fn set_year<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let time = this_time_of(cx, &args, "setYear")?;
    let year = full_year(cx.to_number(args.get(0))?);
    // As in `set`: the conversion can have changed it.
    let time = held(cx, args.this())?.unwrap_or(time);
    let mut now = parts(if time.is_nan() { 0 } else { to_local(cx, time)? });
    now[YEAR] = year;
    let time = from_parts(cx, now, true)?;
    hold(cx, args.this(), time)
}

// ---- as text ----

/// A year with its sign and at least four digits.
fn year_text(year: i64) -> String {
    format!("{}{:04}", if year < 0 { "-" } else { "" }, year.abs())
}

/// Outside the years 1970 to 2037 Chrome takes a zone's name, though not its offset, from a year of the same length
/// that begins on the same day of the week: these, by the day, of 365 days and of 366.
const COMMON_YEARS: [i64; 7] = [2023, 2035, 2019, 2031, 2015, 2027, 2011];
const LEAP_YEARS: [i64; 7] = [2012, 2024, 2008, 2020, 2032, 2016, 2028];

/// The time whose zone name Chrome shows at `time`.
fn naming_time(time: i64) -> i64 {
    const END: i64 = (1 << 31) * 1000;
    if (0..END).contains(&time) {
        return time;
    }
    let number = time.div_euclid(DAY);
    let (year, ..) = year_month_day(number);
    let first = day_number(year, 1, 1);
    let alike = if is_leap(year) { LEAP_YEARS } else { COMMON_YEARS };
    time + (day_number(alike[weekday(first) as usize], 1, 1) - first) * DAY
}

/// `Thu Jan 01 1970`, `00:00:00 GMT+0000 (Coordinated Universal Time)`, or both.
fn text<S: Store>(cx: &Scope<'_, S>, time: f64, date: bool, clock: bool) -> Result<String, Halt> {
    if time.is_nan() {
        return Ok("Invalid Date".to_owned());
    }
    let local = to_local(cx, time)?;
    let mut text = String::new();
    if date {
        let (year, month, day) = year_month_day(local.div_euclid(DAY));
        text = format!("{} {} {day:02} {}", WEEKDAYS[part(local, WEEKDAY) as usize], MONTHS[month as usize - 1], year_text(year));
    }
    if date && clock {
        text.push(' ');
    }
    if clock {
        let time = time as i64;
        let minutes = (local - time) / 60_000;
        let sign = if minutes < 0 { '-' } else { '+' };
        let name = cx.zone(naming_time(time), Side::Utc, |zone| zone.name.clone())?;
        text += &format!("{:02}:{:02}:{:02} ", part(local, HOURS), part(local, MINUTES), part(local, SECONDS));
        text += &format!("GMT{sign}{:02}{:02} ({name})", minutes.abs() / 60, minutes.abs() % 60);
    }
    Ok(text)
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    cx.string(&text(cx, this_time_of(cx, &args, "toString")?, true, true)?)
}

fn to_date_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    cx.string(&text(cx, this_time_of(cx, &args, "toDateString")?, true, false)?)
}

fn to_time_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    cx.string(&text(cx, this_time_of(cx, &args, "toTimeString")?, false, true)?)
}

fn to_utc_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let time = this_time_of(cx, &args, "toUTCString")?;
    if time.is_nan() {
        return cx.string("Invalid Date");
    }
    let time = time as i64;
    let (year, month, day) = year_month_day(time.div_euclid(DAY));
    cx.string(&format!(
        "{}, {day:02} {} {} {:02}:{:02}:{:02} GMT",
        WEEKDAYS[part(time, WEEKDAY) as usize],
        MONTHS[month as usize - 1],
        year_text(year),
        part(time, HOURS),
        part(time, MINUTES),
        part(time, SECONDS)
    ))
}

fn to_iso_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let time = this_time_of(cx, &args, "toISOString")?;
    if time.is_nan() {
        return Err(cx.range_error("Invalid time value"));
    }
    let time = time as i64;
    let (year, month, day) = year_month_day(time.div_euclid(DAY));
    let year = if (0..=9999).contains(&year) { format!("{year:04}") } else { format!("{year:+07}") };
    cx.string(&format!(
        "{year}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        part(time, HOURS),
        part(time, MINUTES),
        part(time, SECONDS),
        part(time, MS)
    ))
}

/// Works on any object: `null` for one whose number is not finite, or else what its `toISOString` returns.
fn to_json<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = cx.to_object(args.this())?;
    let value = cx.to_primitive(object, Hint::Number)?;
    if matches!(cx.kind(value), Kind::Int32 | Kind::Double) && !cx.to_number(value)?.is_finite() {
        return Ok(cx.null());
    }
    let method = cx.get_named(object, "toISOString")?;
    if !cx.is_callable(method) {
        return Err(cx.type_error("toISOString is not a function"));
    }
    cx.call(method, object, &[])
}

/// `Date.prototype[Symbol.toPrimitive]`: the ordinary conversion of any object, by a hint of the caller's.
fn to_primitive<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (object, hint) = (args.this(), args.get(0));
    if !cx.is_object(object) {
        return Err(incompatible(cx, object, "Date.prototype [ @@toPrimitive ]"));
    }
    let known = if cx.is_string(hint) { String::from_utf16(&cx.units(hint)).unwrap_or_default() } else { String::new() };
    let order = match known.as_str() {
        "number" => [names::VALUE_OF, names::TO_STRING],
        "string" | "default" => [names::TO_STRING, names::VALUE_OF],
        _ => return Err(message(cx, "Invalid hint: ", hint)),
    };
    for name in order {
        let method = cx.get(object, name)?;
        if cx.is_callable(method) {
            let value = cx.call(method, object, &[])?;
            if !cx.is_object(value) {
                return Ok(value);
            }
        }
    }
    Err(cx.type_error("Cannot convert object to primitive value"))
}

// ---- what a message calls a value ----

fn incompatible<S: Store>(cx: &Scope<'_, S>, receiver: Local, method: &str) -> Halt {
    message(cx, &format!("Method {method} called on incompatible receiver "), receiver)
}

/// A `TypeError` that ends in what Chrome calls `value`, or what stops the program when that is not known.
fn message<S: Store>(cx: &Scope<'_, S>, before: &str, value: Local) -> Halt {
    match called(cx, value) {
        Ok(name) => cx.type_error(&format!("{before}{name}")),
        Err(halt) => halt,
    }
}

const UNKNOWN: Halt = Halt::Unsupported("what a message calls this object");

/// What Chrome calls a value in a message: found without running any of the program's code.
fn called<S: Store>(outer: &Scope<'_, S>, value: Local) -> Result<String, Halt> {
    let cx = outer.child();
    let plain = |units: Vec<u16>| String::from_utf16(&units).map_err(|_| UNKNOWN);
    if cx.kind(value) == Kind::Symbol {
        let description = cx.symbol_description(value)?;
        let mut text: Vec<u16> = "Symbol(".encode_utf16().collect();
        if !cx.is_undefined(description) {
            text.extend(cx.units(description));
        }
        text.push(u16::from(b')'));
        // Of a long one Chrome shows the start and the end.
        if text.len() > 136 {
            text.splice(63..text.len() - 57, "...<omitted>...".encode_utf16());
        }
        return plain(text);
    }
    if !cx.is_object(value) {
        return plain(cx.to_units(value)?);
    }
    if cx.is_callable(value) || cx.class(value) == Class::Global {
        // A function is its source text, which is not kept.
        return Err(UNKNOWN);
    }
    let to_string = seen(&cx, value, names::TO_STRING)?;
    let of_errors = seen(&cx, cx.at(intrinsic::ERROR_PROTO), names::TO_STRING)?;
    let same = |f: Option<Local>| matches!((to_string, f), (Some(own), Some(f)) if cx.same(own, f));
    if cx.class(value) == Class::Error || same(of_errors) {
        let mut both = [String::new(), String::new()];
        for (text, key) in both.iter_mut().zip([names::NAME, names::MESSAGE]) {
            match seen(&cx, value, key)? {
                Some(found) if cx.is_string(found) => *text = plain(cx.units(found))?,
                _ => return Err(UNKNOWN),
            }
        }
        let [name, message] = both;
        return Ok(if message.is_empty() {
            name
        } else if name.is_empty() {
            message
        } else {
            format!("{name}: {message}")
        });
    }
    // An object that has `Object`'s own `toString` goes by its constructor's name.
    if same(Some(cx.at(kept::OBJECT_TO_STRING))) {
        if let Some(constructor) = seen(&cx, value, names::CONSTRUCTOR)?.filter(|f| cx.is_callable(*f)) {
            if let Some(name) = cx.made_name(constructor)? {
                return Ok(format!("#<{}>", plain(cx.units(name))?));
            }
        }
    }
    if let Some(tag) = seen(&cx, value, Key::TO_STRING_TAG)?.filter(|tag| cx.is_string(*tag)) {
        return Ok(format!("[object {}]", plain(cx.units(tag))?));
    }
    let tag = match cx.class(value) {
        Class::Array => "Array",
        Class::Boolean => "Boolean",
        Class::Number => "Number",
        Class::String => "String",
        Class::Date => "Date",
        Class::Ordinary => "Object",
        _ => return Err(UNKNOWN),
    };
    Ok(format!("[object {tag}]"))
}

/// The value of a data property of `object` or of what it inherits from. A property with a getter counts as none; one
/// that is not built yet stops the program.
fn seen<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local, key: Key) -> Result<Option<Local<'s>>, Halt> {
    let mut at = object;
    while cx.is_object(at) {
        if is_absent(cx, at, key)? {
            return Err(UNKNOWN);
        }
        if let Some((attrs, value, _)) = cx.own(at, key)? {
            return Ok((!attrs.accessor()).then_some(value));
        }
        at = cx.proto(at)?;
    }
    Ok(None)
}
