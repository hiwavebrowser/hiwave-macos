//! `Intl.DateTimeFormat` (ECMA-402 §11) and `Date.prototype.toLocale{,Date,Time}String`.
mod format;

use self::format::{format_parts, Config, HOUR_CYCLES, MONTH_OPTS, NUM2, STYLES, TZ_NAMES, WIDTHS3};
use super::{base_locale_of, canonical_list, invalid, supported_canonical, values, Options, ENGLISH};
use crate::iterator::wrong_receiver;
use crate::{built, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};

const FURTHEST: f64 = 8.64e15;

const PACKED: u8 = 0;
const LOCALE: u8 = 1;
const TIME_ZONE: u8 = 2;
const CAL_NU: u8 = 3;
const BOUND: u8 = 4;
const SLOTS: u8 = 5;

pub(super) fn install<S: Store>(outer: &Scope<'_, S>, intl: Local) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    let maker = cx.constructor("DateTimeFormat", 0, construct::<S>)?;
    cx.define(maker, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(&cx, maker, &[built("supportedLocalesOf", 1, supported::<S>)])?;
    cx.define(intl, cx.key("DateTimeFormat")?, maker, Attrs::HIDDEN)?;
    link(&cx, proto, maker)?;
    members(
        &cx,
        proto,
        &[
            built("resolvedOptions", 0, resolved_options::<S>),
            built("formatToParts", 1, format_to_parts::<S>),
            built("formatRange", 2, format_range::<S, false>),
            built("formatRangeToParts", 2, format_range::<S, true>),
        ],
    )?;
    cx.define_accessor(
        proto,
        cx.key("format")?,
        cx.function("get format", 0, format_getter::<S>)?,
        cx.undefined(),
        Attrs::CONFIGURABLE,
    )?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Intl.DateTimeFormat")?, Attrs::CONFIGURABLE)
}

fn supported<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    supported_canonical(cx, &args, "Intl.DateTimeFormat.supportedLocalesOf")
}

#[derive(Clone, Copy)]
pub(crate) enum DateDefaults {
    Date,
    Time,
    All,
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let default = cx.get(args.callee(), names::PROTOTYPE)?;
    let proto = match args.new_target() {
        Some(target) if !cx.same(target, args.callee()) => {
            let own = cx.get(target, names::PROTOTYPE)?;
            if cx.is_object(own) { own } else { default }
        }
        _ => default,
    };
    let made = cx.object_with(proto, Class::DateTimeFormat, SLOTS)?;
    let (cfg, locale, tz, cal_nu) = init_options(cx, args.get(0), args.get(1), DateDefaults::Date)?;
    cx.set_slot(made, PACKED, cx.number(cfg.pack()));
    cx.set_slot(made, LOCALE, cx.string(&locale)?);
    let tz_val = match tz { Some(t) => cx.string(&t)?, None => cx.undefined() };
    cx.set_slot(made, TIME_ZONE, tz_val);
    cx.set_slot(made, CAL_NU, cx.string(&cal_nu)?);
    cx.set_slot(made, BOUND, cx.undefined());
    Ok(made)
}

/// Shared `Date.prototype.toLocale{,Date,Time}String` entry point.
pub(crate) fn date_to_locale<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    time: f64,
    locales: Local<'s>,
    options: Local<'s>,
    defaults: DateDefaults,
) -> Out<'s> {
    if time.is_nan() {
        return cx.string("Invalid Date");
    }
    let (cfg, _, tz, _) = init_options(cx, locales, options, defaults)?;
    let parts = format_parts(cx, cfg, tz.as_deref(), time as i64)?;
    let mut out = String::new();
    for (_, v) in parts {
        out.push_str(&v);
    }
    cx.string(&out)
}

fn opt_enum<S: Store>(
    cx: &Scope<'_, S>,
    opts: &Options<'_, '_, S>,
    name: &str,
    allowed: &[&str],
) -> Result<u8, Halt> {
    let v = opts.get(name)?;
    if cx.is_undefined(v) {
        return Ok(0);
    }
    Ok(opts.place(name, v, allowed)? as u8 + 1)
}

fn is_bcp47_type(text: &str) -> bool {
    !text.is_empty()
        && text.is_ascii()
        && text.split('-').all(|p| (3..=8).contains(&p.len()) && p.bytes().all(|c| c.is_ascii_alphanumeric()))
}

fn init_options<S: Store>(
    cx: &Scope<'_, S>,
    locales: Local,
    options: Local,
    defaults: DateDefaults,
) -> Result<(Config, String, Option<String>, String), Halt> {
    let list = canonical_list(cx, locales)?;
    let resolved_locale = list
        .first()
        .map(|t| base_locale_of(t).to_owned())
        .or_else(|| cx.locale().map(str::to_owned))
        .ok_or(Halt::Unsupported("the locale of a host that gives none, or another than English"))?;
    let opts = Options::new(cx, options, "Intl.DateTimeFormat")?;
    opts.one_of("localeMatcher", &["best fit", "lookup"])?;

    let calendar = match opts.get("calendar")? {
        v if cx.is_undefined(v) => "gregory".to_owned(),
        v => {
            let units = cx.to_units(v)?;
            let s = String::from_utf16_lossy(&units);
            if !is_bcp47_type(&s) { return Err(invalid(cx, "Invalid calendar : ", &units)); }
            s.to_ascii_lowercase()
        }
    };
    let num_sys = match opts.get("numberingSystem")? {
        v if cx.is_undefined(v) => "latn".to_owned(),
        v => {
            let units = cx.to_units(v)?;
            let s = String::from_utf16_lossy(&units);
            if !is_bcp47_type(&s) { return Err(invalid(cx, "Invalid numberingSystem : ", &units)); }
            s.to_ascii_lowercase()
        }
    };
    let hour12_val = opts.get("hour12")?;
    let hour12 = (!cx.is_undefined(hour12_val)).then(|| cx.to_boolean(hour12_val));
    let hc_opt = opt_enum(cx, &opts, "hourCycle", &HOUR_CYCLES)?;

    let tz_val = opts.get("timeZone")?;
    let time_zone = if cx.is_undefined(tz_val) {
        None
    } else {
        let units = cx.to_units(tz_val)?;
        let raw = String::from_utf16_lossy(&units);
        let canon = values::canonical_time_zone(&raw).ok_or_else(|| invalid(cx, "Invalid time zone specified: ", &units))?;
        Some(canon)
    };

    let mut cfg = Config {
        weekday: opt_enum(cx, &opts, "weekday", &WIDTHS3)?,
        era: opt_enum(cx, &opts, "era", &WIDTHS3)?,
        year: opt_enum(cx, &opts, "year", &NUM2)?,
        month: opt_enum(cx, &opts, "month", &MONTH_OPTS)?,
        day: opt_enum(cx, &opts, "day", &NUM2)?,
        day_period: opt_enum(cx, &opts, "dayPeriod", &WIDTHS3)?,
        hour: opt_enum(cx, &opts, "hour", &NUM2)?,
        minute: opt_enum(cx, &opts, "minute", &NUM2)?,
        second: opt_enum(cx, &opts, "second", &NUM2)?,
        frac_digits: opts.number("fractionalSecondDigits", 1, 3)?.unwrap_or(0) as u8,
        tz_name: opt_enum(cx, &opts, "timeZoneName", &TZ_NAMES)?,
        ..Config::default()
    };
    opts.one_of("formatMatcher", &["best fit", "basic"])?;
    cfg.date_style = opt_enum(cx, &opts, "dateStyle", &STYLES)?;
    cfg.time_style = opt_enum(cx, &opts, "timeStyle", &STYLES)?;

    if (cfg.date_style != 0 || cfg.time_style != 0) && cfg.has_components() {
        return Err(cx.type_error("Invalid option : option"));
    }
    if cfg.date_style == 0 && cfg.time_style == 0 && !cfg.has_components() {
        match defaults {
            DateDefaults::Date => { cfg.year = 1; cfg.month = 1; cfg.day = 1; }
            DateDefaults::Time => { cfg.hour = 1; cfg.minute = 2; cfg.second = 2; }
            DateDefaults::All => { cfg.year = 1; cfg.month = 1; cfg.day = 1; cfg.hour = 1; cfg.minute = 2; cfg.second = 2; }
        }
    }
    if cfg.has_time() {
        cfg.hour_cycle = match hour12 {
            Some(true) => 2,  // h12
            Some(false) => 3, // h23
            None if hc_opt != 0 => hc_opt,
            None => if ENGLISH.iter().any(|e| resolved_locale.eq_ignore_ascii_case(e)) { 2 } else { 3 },
        };
    }
    Ok((cfg, resolved_locale, time_zone, format!("{calendar}|{num_sys}")))
}

fn check_dtf<S: Store>(cx: &Scope<'_, S>, this: Local, method: &str) -> Result<(Config, String, Option<String>, String), Halt> {
    if !cx.is_object(this) || cx.class(this) != Class::DateTimeFormat {
        return Err(wrong_receiver(cx, this, method));
    }
    let cfg = Config::unpack(cx.to_number(cx.slot(this, PACKED)?)?);
    let locale = String::from_utf16_lossy(&cx.units(cx.slot(this, LOCALE)?));
    let tz_slot = cx.slot(this, TIME_ZONE)?;
    let tz = if cx.is_string(tz_slot) { Some(String::from_utf16_lossy(&cx.units(tz_slot))) } else { None };
    let cal_nu = String::from_utf16_lossy(&cx.units(cx.slot(this, CAL_NU)?));
    Ok((cfg, locale, tz, cal_nu))
}

fn time_arg<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<i64, Halt> {
    if cx.is_object(val) {
        let epoch_ms: Option<i64> = match cx.class(val) {
            Class::TemporalInstant => cx.with_host_data(val, |a| {
                a.downcast_ref::<temporal_rs::Instant>().map(|i| i.epoch_milliseconds())
            }).flatten(),
            Class::TemporalPlainDate => cx.with_host_data(val, |a| {
                a.downcast_ref::<temporal_rs::PlainDate>().map(|d| (d.epoch_ns_for_utc().0 / 1_000_000) as i64)
            }).flatten(),
            Class::TemporalPlainTime => cx.with_host_data(val, |a| {
                a.downcast_ref::<temporal_rs::PlainTime>().map(|t| (t.epoch_ns_for_utc().0 / 1_000_000) as i64)
            }).flatten(),
            Class::TemporalPlainDateTime => cx.with_host_data(val, |a| {
                a.downcast_ref::<temporal_rs::PlainDateTime>().map(|d| (d.epoch_ns_for_utc().0 / 1_000_000) as i64)
            }).flatten(),
            Class::TemporalPlainYearMonth => cx.with_host_data(val, |a| {
                a.downcast_ref::<temporal_rs::PlainYearMonth>().map(|d| (d.epoch_ns_for_utc().0 / 1_000_000) as i64)
            }).flatten(),
            Class::TemporalPlainMonthDay => cx.with_host_data(val, |a| {
                a.downcast_ref::<temporal_rs::PlainMonthDay>().map(|d| (d.epoch_ns_for_utc().0 / 1_000_000) as i64)
            }).flatten(),
            Class::TemporalZonedDateTime => {
                return Err(cx.type_error("Intl.DateTimeFormat cannot format Temporal.ZonedDateTime directly"));
            }
            _ => None,
        };
        if let Some(ms) = epoch_ms {
            return Ok(ms);
        }
    }
    let ms = if cx.is_undefined(val) { cx.now()? } else { cx.to_number(val)? };
    if !ms.is_finite() || ms.abs() > FURTHEST {
        return Err(cx.range_error("Invalid time value"));
    }
    Ok(ms.trunc() as i64)
}

fn format_getter<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    let _ = check_dtf(cx, this, "get Intl.DateTimeFormat.prototype.format")?;
    let bound = cx.slot(this, BOUND)?;
    if cx.is_callable(bound) {
        return Ok(bound);
    }
    let f = cx.closure("", 1, bound_format::<S>, false, 1)?;
    cx.set_slot(f, 0, this);
    cx.set_slot(this, BOUND, f);
    Ok(f)
}

fn bound_format<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let dtf = cx.slot(args.callee(), 0)?;
    let (cfg, _, tz, _) = check_dtf(cx, dtf, "Intl.DateTimeFormat.prototype.format")?;
    let ms = time_arg(cx, args.get(0))?;
    let parts = format_parts(cx, cfg, tz.as_deref(), ms)?;
    let mut out = String::new();
    for (_, v) in parts {
        out.push_str(&v);
    }
    cx.string(&out)
}

fn format_to_parts<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (cfg, _, tz, _) = check_dtf(cx, args.this(), "Intl.DateTimeFormat.prototype.formatToParts")?;
    let ms = time_arg(cx, args.get(0))?;
    let parts = format_parts(cx, cfg, tz.as_deref(), ms)?;
    let list = cx.array()?;
    for (i, (kind, val)) in parts.into_iter().enumerate() {
        let each = cx.child();
        let obj = each.object()?;
        each.create(obj, each.key("type")?, each.string(kind)?)?;
        each.create(obj, each.key("value")?, each.string(&val)?)?;
        each.create(list, Key::Index(i as u32), obj)?;
    }
    Ok(list)
}

fn format_range<'s, S: Store, const PARTS: bool>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let method = if PARTS { "Intl.DateTimeFormat.prototype.formatRangeToParts" } else { "Intl.DateTimeFormat.prototype.formatRange" };
    let (cfg, _, tz, _) = check_dtf(cx, args.this(), method)?;
    let (start, end) = (args.get(0), args.get(1));
    if cx.is_undefined(start) || cx.is_undefined(end) {
        return Err(cx.type_error("startDate and endDate are required"));
    }
    let s_ms = time_arg(cx, start)?;
    let e_ms = time_arg(cx, end)?;
    let sp = format_parts(cx, cfg, tz.as_deref(), s_ms)?;
    let ep = format_parts(cx, cfg, tz.as_deref(), e_ms)?;
    let s_text: String = sp.iter().map(|(_, v)| v.as_str()).collect();
    let e_text: String = ep.iter().map(|(_, v)| v.as_str()).collect();
    if !PARTS {
        return if s_text == e_text { cx.string(&s_text) } else { cx.string(&format!("{s_text} \u{2013} {e_text}")) };
    }
    let list = cx.array()?;
    let mut idx = 0u32;
    let mut push = |kind: &str, val: &str, src: &str| -> Result<(), Halt> {
        let each = cx.child();
        let obj = each.object()?;
        each.create(obj, each.key("type")?, each.string(kind)?)?;
        each.create(obj, each.key("value")?, each.string(val)?)?;
        each.create(obj, each.key("source")?, each.string(src)?)?;
        each.create(list, Key::Index(idx), obj)?;
        idx += 1;
        Ok(())
    };
    if s_text == e_text {
        for (k, v) in &sp { push(k, v, "shared")?; }
    } else {
        for (k, v) in &sp { push(k, v, "startRange")?; }
        push("literal", " \u{2013} ", "shared")?;
        for (k, v) in &ep { push(k, v, "endRange")?; }
    }
    Ok(list)
}

fn resolved_options<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (cfg, locale, tz, cal_nu) = check_dtf(cx, args.this(), "Intl.DateTimeFormat.prototype.resolvedOptions")?;
    let (calendar, numbering_system) = cal_nu.split_once('|').unwrap_or(("gregory", "latn"));
    let tz_name = tz.as_deref().unwrap_or("UTC");
    let out = cx.object()?;
    cx.create(out, cx.key("locale")?, cx.string(&locale)?)?;
    cx.create(out, cx.key("calendar")?, cx.string(calendar)?)?;
    cx.create(out, cx.key("numberingSystem")?, cx.string(numbering_system)?)?;
    cx.create(out, cx.key("timeZone")?, cx.string(tz_name)?)?;
    if cfg.hour_cycle != 0 {
        let hc = HOUR_CYCLES[(cfg.hour_cycle - 1) as usize];
        cx.create(out, cx.key("hourCycle")?, cx.string(hc)?)?;
        cx.create(out, cx.key("hour12")?, cx.boolean(matches!(cfg.hour_cycle, 1 | 2)))?;
    }
    let put = |k: &str, idx: u8, table: &[&str]| -> Result<(), Halt> {
        if idx != 0 {
            cx.create(out, cx.key(k)?, cx.string(table[(idx - 1) as usize])?)?;
        }
        Ok(())
    };
    put("weekday", cfg.weekday, &WIDTHS3)?;
    put("era", cfg.era, &WIDTHS3)?;
    put("year", cfg.year, &NUM2)?;
    put("month", cfg.month, &MONTH_OPTS)?;
    put("day", cfg.day, &NUM2)?;
    put("dayPeriod", cfg.day_period, &WIDTHS3)?;
    put("hour", cfg.hour, &NUM2)?;
    put("minute", cfg.minute, &NUM2)?;
    put("second", cfg.second, &NUM2)?;
    if cfg.frac_digits != 0 {
        cx.create(out, cx.key("fractionalSecondDigits")?, cx.int(i32::from(cfg.frac_digits)))?;
    }
    put("timeZoneName", cfg.tz_name, &TZ_NAMES)?;
    put("dateStyle", cfg.date_style, &STYLES)?;
    put("timeStyle", cfg.time_style, &STYLES)?;
    Ok(out)
}
