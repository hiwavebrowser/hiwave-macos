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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TemporalKind {
    None,
    Instant,
    PlainDate,
    PlainTime,
    PlainDateTime,
    PlainYearMonth,
    PlainMonthDay,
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

/// Shared `Temporal.{Instant,Plain*}.prototype.toLocaleString` entry point.
pub(crate) fn temporal_to_locale<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    epoch_ms: i64,
    kind: TemporalKind,
    t_cal: Option<&str>,
    locales: Local<'s>,
    options: Local<'s>,
) -> Out<'s> {
    let (cfg, locale, tz, cal_nu) = init_options(cx, locales, options, DateDefaults::Date)?;
    let dtf_cal = cal_nu.split_once('|').map(|(c, _)| c).unwrap_or("gregory");
    let (adj, adj_tz) = adjust_for_temporal(cx, cfg, &locale, tz, dtf_cal, kind, t_cal)?;
    let parts = format_parts(cx, adj, adj_tz.as_deref(), epoch_ms)?;
    let mut out = String::new();
    for (_, v) in parts {
        out.push_str(&v);
    }
    cx.string(&out)
}

/// `Temporal.ZonedDateTime.prototype.toLocaleString` entry point.
pub(crate) fn zoned_to_locale<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    epoch_ms: i64,
    tz_id: &str,
    cal_id: &str,
    locales: Local<'s>,
    options: Local<'s>,
) -> Out<'s> {
    let (mut cfg, _, tz_opt, cal_nu) = init_options(cx, locales, options, DateDefaults::All)?;
    if tz_opt.is_some() {
        return Err(cx.type_error("timeZone option is not allowed in Temporal.ZonedDateTime.prototype.toLocaleString"));
    }
    let dtf_cal = cal_nu.split_once('|').map(|(c, _)| c).unwrap_or("gregory");
    if cal_id != "iso8601" && canonical_calendar(cal_id) != canonical_calendar(dtf_cal) {
        return Err(cx.range_error("Temporal.ZonedDateTime calendar does not match DateTimeFormat calendar"));
    }
    if cfg.is_default != 0 {
        cfg.tz_name = 1;
    }
    let parts = format_parts(cx, cfg, Some(tz_id), epoch_ms)?;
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

fn canonical_calendar(cal: &str) -> &str {
    match cal {
        "islamicc" => "islamic-civil",
        other => other,
    }
}

fn supported_calendar(cal: &str) -> &'static str {
    match canonical_calendar(cal) {
        "buddhist" => "buddhist",
        "chinese" => "chinese",
        "coptic" => "coptic",
        "dangi" => "dangi",
        "ethioaa" => "ethioaa",
        "ethiopic" => "ethiopic",
        "gregory" => "gregory",
        "hebrew" => "hebrew",
        "indian" => "indian",
        "islamic-civil" => "islamic-civil",
        "islamic-tbla" => "islamic-tbla",
        "islamic-umalqura" => "islamic-umalqura",
        "iso8601" => "iso8601",
        "japanese" => "japanese",
        "persian" => "persian",
        "roc" => "roc",
        _ => "gregory",
    }
}

fn tag_u_ext(tag: &str, key: &str) -> Option<String> {
    let mut parts = tag.split('-');
    while let Some(p) = parts.next() {
        if p.eq_ignore_ascii_case("u") {
            let mut cur = parts.next();
            while let Some(k) = cur {
                if k.len() == 1 { break; }
                if k.eq_ignore_ascii_case(key) {
                    let mut vals = Vec::new();
                    cur = parts.next();
                    while let Some(v) = cur {
                        if v.len() <= 2 { break; }
                        vals.push(v.to_ascii_lowercase());
                        cur = parts.next();
                    }
                    if !vals.is_empty() { return Some(vals.join("-")); }
                    continue;
                }
                cur = parts.next();
            }
            break;
        }
    }
    None
}

fn init_options<S: Store>(
    cx: &Scope<'_, S>,
    locales: Local,
    options: Local,
    defaults: DateDefaults,
) -> Result<(Config, String, Option<String>, String), Halt> {
    let list = canonical_list(cx, locales)?;
    let raw_tag = list.first().map(String::as_str).unwrap_or("");
    let resolved_locale = list
        .first()
        .map(|t| base_locale_of(t).to_owned())
        .or_else(|| cx.locale().map(str::to_owned))
        .ok_or(Halt::Unsupported("the locale of a host that gives none, or another than English"))?;
    let opts = Options::new(cx, options, "Intl.DateTimeFormat")?;
    opts.one_of("localeMatcher", &["best fit", "lookup"])?;

    let tag_cal = tag_u_ext(raw_tag, "ca");
    let calendar = match opts.get("calendar")? {
        v if cx.is_undefined(v) => tag_cal.as_deref().map(supported_calendar).unwrap_or("gregory").to_owned(),
        v => {
            let units = cx.to_units(v)?;
            let s = String::from_utf16_lossy(&units);
            if !is_bcp47_type(&s) { return Err(invalid(cx, "Invalid calendar : ", &units)); }
            supported_calendar(&s.to_ascii_lowercase()).to_owned()
        }
    };
    let tag_nu = tag_u_ext(raw_tag, "nu");
    let num_sys = match opts.get("numberingSystem")? {
        v if cx.is_undefined(v) => tag_nu.unwrap_or_else(|| "latn".to_owned()),
        v => {
            let units = cx.to_units(v)?;
            let s = String::from_utf16_lossy(&units);
            if !is_bcp47_type(&s) { return Err(invalid(cx, "Invalid numberingSystem : ", &units)); }
            s.to_ascii_lowercase()
        }
    };
    let hour12_val = opts.get("hour12")?;
    let hour12 = (!cx.is_undefined(hour12_val)).then(|| cx.to_boolean(hour12_val));
    let tag_hc = tag_u_ext(raw_tag, "hc").and_then(|s| HOUR_CYCLES.iter().position(|h| *h == s).map(|i| i as u8 + 1)).unwrap_or(0);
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
        cfg.is_default = 1;
        match defaults {
            DateDefaults::Date => { cfg.year = 1; cfg.month = 1; cfg.day = 1; }
            DateDefaults::Time => { cfg.hour = 1; cfg.minute = 2; cfg.second = 2; }
            DateDefaults::All => { cfg.year = 1; cfg.month = 1; cfg.day = 1; cfg.hour = 1; cfg.minute = 2; cfg.second = 2; }
        }
    }
    let eff_hc = match hour12 {
        Some(true) => 2,  // h12
        Some(false) => 3, // h23
        None if hc_opt != 0 => hc_opt,
        None if tag_hc != 0 => tag_hc,
        None => if ENGLISH.iter().any(|e| resolved_locale.eq_ignore_ascii_case(e)) { 2 } else { 3 },
    };
    if cfg.has_time() || hour12.is_some() || hc_opt != 0 {
        cfg.hour_cycle = eff_hc;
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

fn extract_time_arg<S: Store>(cx: &Scope<'_, S>, val: Local) -> Result<(i64, TemporalKind, Option<String>), Halt> {
    if cx.is_object(val) {
        let info: Option<(i64, TemporalKind, Option<String>)> = match cx.class(val) {
            Class::TemporalInstant => cx.with_host_data(val, |a| {
                a.downcast_ref::<temporal_rs::Instant>()
                    .map(|i| (i.epoch_milliseconds(), TemporalKind::Instant, None))
            }).flatten(),
            Class::TemporalPlainDate => cx.with_host_data(val, |a| {
                a.downcast_ref::<temporal_rs::PlainDate>()
                    .map(|d| ((d.epoch_ns_for_utc().0 / 1_000_000) as i64, TemporalKind::PlainDate, Some(d.calendar().identifier().to_owned())))
            }).flatten(),
            Class::TemporalPlainTime => cx.with_host_data(val, |a| {
                a.downcast_ref::<temporal_rs::PlainTime>()
                    .map(|t| ((t.epoch_ns_for_utc().0 / 1_000_000) as i64, TemporalKind::PlainTime, None))
            }).flatten(),
            Class::TemporalPlainDateTime => cx.with_host_data(val, |a| {
                a.downcast_ref::<temporal_rs::PlainDateTime>()
                    .map(|d| ((d.epoch_ns_for_utc().0 / 1_000_000) as i64, TemporalKind::PlainDateTime, Some(d.calendar().identifier().to_owned())))
            }).flatten(),
            Class::TemporalPlainYearMonth => cx.with_host_data(val, |a| {
                a.downcast_ref::<temporal_rs::PlainYearMonth>()
                    .map(|d| ((d.epoch_ns_for_utc().0 / 1_000_000) as i64, TemporalKind::PlainYearMonth, Some(d.calendar_id().to_owned())))
            }).flatten(),
            Class::TemporalPlainMonthDay => cx.with_host_data(val, |a| {
                a.downcast_ref::<temporal_rs::PlainMonthDay>()
                    .map(|d| ((d.epoch_ns_for_utc().0 / 1_000_000) as i64, TemporalKind::PlainMonthDay, Some(d.calendar_id().to_owned())))
            }).flatten(),
            Class::TemporalZonedDateTime => {
                return Err(cx.type_error("Intl.DateTimeFormat cannot format Temporal.ZonedDateTime directly"));
            }
            _ => None,
        };
        if let Some(hit) = info {
            return Ok(hit);
        }
    }
    let ms = if cx.is_undefined(val) { cx.now()? } else { cx.to_number(val)? };
    if !ms.is_finite() || ms.abs() > FURTHEST {
        return Err(cx.range_error("Invalid time value"));
    }
    Ok((ms.trunc() as i64, TemporalKind::None, None))
}

fn adjust_for_temporal<S: Store>(
    cx: &Scope<'_, S>,
    cfg: Config,
    locale: &str,
    tz: Option<String>,
    dtf_cal: &str,
    kind: TemporalKind,
    t_cal: Option<&str>,
) -> Result<(Config, Option<String>), Halt> {
    if matches!(kind, TemporalKind::None | TemporalKind::Instant) {
        return Ok((cfg, tz));
    }
    if let Some(cal) = t_cal {
        if cal != "iso8601" && canonical_calendar(cal) != canonical_calendar(dtf_cal) {
            return Err(cx.range_error("Temporal object calendar does not match DateTimeFormat calendar"));
        }
    }
    let default_hc = if cfg.hour_cycle != 0 {
        cfg.hour_cycle
    } else if ENGLISH.iter().any(|e| locale.eq_ignore_ascii_case(e)) {
        2
    } else {
        3
    };
    let mut c = cfg;
    c.tz_name = 0;
    let implicit = c.is_default != 0 || (c.date_style == 0 && c.time_style == 0 && !c.has_date() && !c.has_time());
    match kind {
        TemporalKind::PlainDate => {
            if c.time_style != 0 {
                return Err(cx.type_error("timeStyle conflicts with Temporal.PlainDate"));
            }
            if implicit {
                c = Config { year: 1, month: 1, day: 1, ..Config::default() };
            } else if c.date_style == 0 {
                if !c.has_date() {
                    return Err(cx.type_error("No date options available for Temporal.PlainDate"));
                }
                if c.era != 0 && c.year == 0 && c.month == 0 && c.day == 0 {
                    c.year = 1; c.month = 1; c.day = 1;
                }
                c.hour = 0; c.minute = 0; c.second = 0; c.frac_digits = 0; c.day_period = 0;
            }
        }
        TemporalKind::PlainTime => {
            if c.date_style != 0 {
                return Err(cx.type_error("dateStyle conflicts with Temporal.PlainTime"));
            }
            if implicit {
                c = Config { hour: 1, minute: 2, second: 2, hour_cycle: default_hc, ..Config::default() };
            } else if c.time_style != 0 {
                c = c.effective();
                c.time_style = 0; c.tz_name = 0;
            } else {
                if !c.has_time() {
                    return Err(cx.type_error("No time options available for Temporal.PlainTime"));
                }
                c.weekday = 0; c.era = 0; c.year = 0; c.month = 0; c.day = 0;
            }
        }
        TemporalKind::PlainDateTime => {
            if implicit {
                c = Config { year: 1, month: 1, day: 1, hour: 1, minute: 2, second: 2, hour_cycle: default_hc, ..Config::default() };
            } else if c.time_style != 0 || c.date_style != 0 {
                c = c.effective();
                c.date_style = 0; c.time_style = 0; c.tz_name = 0;
            } else if c.era != 0 && c.year == 0 && c.month == 0 && c.day == 0 && !c.has_time() {
                c.year = 1; c.month = 1; c.day = 1;
            }
        }
        TemporalKind::PlainYearMonth => {
            if c.time_style != 0 {
                return Err(cx.type_error("timeStyle conflicts with Temporal.PlainYearMonth"));
            }
            if implicit {
                c = Config { year: 1, month: 1, ..Config::default() };
            } else if c.date_style != 0 {
                c = c.effective();
                c.date_style = 0; c.day = 0; c.weekday = 0; c.tz_name = 0;
            } else {
                if c.year == 0 && c.month == 0 && c.era == 0 {
                    return Err(cx.type_error("No year/month options available for Temporal.PlainYearMonth"));
                }
                if c.era != 0 && c.year == 0 && c.month == 0 {
                    c.year = 1; c.month = 1;
                }
                c.day = 0; c.weekday = 0; c.hour = 0; c.minute = 0; c.second = 0; c.frac_digits = 0; c.day_period = 0;
            }
        }
        TemporalKind::PlainMonthDay => {
            if c.time_style != 0 {
                return Err(cx.type_error("timeStyle conflicts with Temporal.PlainMonthDay"));
            }
            if implicit {
                c = Config { month: 1, day: 1, ..Config::default() };
            } else if c.date_style != 0 {
                c = c.effective();
                c.date_style = 0; c.year = 0; c.era = 0; c.weekday = 0; c.tz_name = 0;
            } else {
                if c.month == 0 && c.day == 0 {
                    return Err(cx.type_error("No month/day options available for Temporal.PlainMonthDay"));
                }
                c.year = 0; c.era = 0; c.weekday = 0; c.hour = 0; c.minute = 0; c.second = 0; c.frac_digits = 0; c.day_period = 0;
            }
        }
        TemporalKind::None | TemporalKind::Instant => {}
    }
    Ok((c, Some("UTC".to_owned())))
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
    let (cfg, locale, tz, cal_nu) = check_dtf(cx, dtf, "Intl.DateTimeFormat.prototype.format")?;
    let dtf_cal = cal_nu.split_once('|').map(|(c, _)| c).unwrap_or("gregory");
    let (ms, kind, t_cal) = extract_time_arg(cx, args.get(0))?;
    let (adj, adj_tz) = adjust_for_temporal(cx, cfg, &locale, tz, dtf_cal, kind, t_cal.as_deref())?;
    let parts = format_parts(cx, adj, adj_tz.as_deref(), ms)?;
    let mut out = String::new();
    for (_, v) in parts {
        out.push_str(&v);
    }
    cx.string(&out)
}

fn format_to_parts<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (cfg, locale, tz, cal_nu) = check_dtf(cx, args.this(), "Intl.DateTimeFormat.prototype.formatToParts")?;
    let dtf_cal = cal_nu.split_once('|').map(|(c, _)| c).unwrap_or("gregory");
    let (ms, kind, t_cal) = extract_time_arg(cx, args.get(0))?;
    let (adj, adj_tz) = adjust_for_temporal(cx, cfg, &locale, tz, dtf_cal, kind, t_cal.as_deref())?;
    let parts = format_parts(cx, adj, adj_tz.as_deref(), ms)?;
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
    let (cfg, locale, tz, cal_nu) = check_dtf(cx, args.this(), method)?;
    let dtf_cal = cal_nu.split_once('|').map(|(c, _)| c).unwrap_or("gregory");
    let (start, end) = (args.get(0), args.get(1));
    if cx.is_undefined(start) || cx.is_undefined(end) {
        return Err(cx.type_error("startDate and endDate are required"));
    }
    let (s_ms, s_kind, s_cal) = extract_time_arg(cx, start)?;
    let (e_ms, e_kind, e_cal) = extract_time_arg(cx, end)?;
    if s_kind != e_kind {
        return Err(cx.type_error("Cannot format range of mismatched Temporal types"));
    }
    let (adj, adj_tz) = adjust_for_temporal(cx, cfg, &locale, tz, dtf_cal, s_kind, s_cal.as_deref())?;
    if let Some(cal) = e_cal.as_deref() {
        if cal != "iso8601" && canonical_calendar(cal) != canonical_calendar(dtf_cal) {
            return Err(cx.range_error("Temporal object calendar does not match DateTimeFormat calendar"));
        }
    }
    let sp = format_parts(cx, adj, adj_tz.as_deref(), s_ms)?;
    let ep = format_parts(cx, adj, adj_tz.as_deref(), e_ms)?;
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
    let host_tz = if tz.is_none() {
        cx.time_zone_id().and_then(values::canonical_time_zone)
    } else {
        None
    };
    let tz_name = tz.as_deref().or(host_tz.as_deref()).unwrap_or("UTC");
    let out = cx.object()?;
    cx.create(out, cx.key("locale")?, cx.string(&locale)?)?;
    cx.create(out, cx.key("calendar")?, cx.string(calendar)?)?;
    cx.create(out, cx.key("numberingSystem")?, cx.string(numbering_system)?)?;
    cx.create(out, cx.key("timeZone")?, cx.string(tz_name)?)?;
    if cfg.has_time() && cfg.hour_cycle != 0 {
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
