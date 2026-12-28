//! Formatting, packed option state, and time-zone offset calculations for `Intl.DateTimeFormat`.
use crate::date::calendar::{day_number, weekday, year_month_day, DAY};
use sg_vm::{Halt, Scope, Side, Store};

pub(super) const STYLES: [&str; 4] = ["full", "long", "medium", "short"];
pub(super) const WIDTHS3: [&str; 3] = ["narrow", "short", "long"];
pub(super) const NUM2: [&str; 2] = ["numeric", "2-digit"];
pub(super) const MONTH_OPTS: [&str; 5] = ["numeric", "2-digit", "narrow", "short", "long"];
pub(super) const TZ_NAMES: [&str; 6] = ["short", "long", "shortOffset", "longOffset", "shortGeneric", "longGeneric"];
pub(super) const HOUR_CYCLES: [&str; 4] = ["h11", "h12", "h23", "h24"];

/// Packed options for an `Intl.DateTimeFormat` instance (fits in 48 bits of an `f64`).
/// Each optional field uses `0` for `None` and `1 + index` for `Some(index)`.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Config {
    pub(super) date_style: u8,
    pub(super) time_style: u8,
    pub(super) weekday: u8,
    pub(super) era: u8,
    pub(super) year: u8,
    pub(super) month: u8,
    pub(super) day: u8,
    pub(super) day_period: u8,
    pub(super) hour: u8,
    pub(super) minute: u8,
    pub(super) second: u8,
    pub(super) frac_digits: u8,
    pub(super) tz_name: u8,
    /// `0` = none, `1..=4` = `h11/h12/h23/h24`.
    pub(super) hour_cycle: u8,
    /// `1` when default date components were filled in because no explicit components/styles were given.
    pub(super) is_default: u8,
}

impl Config {
    pub(super) fn has_date(&self) -> bool {
        self.date_style != 0 || self.weekday != 0 || self.era != 0 || self.year != 0 || self.month != 0 || self.day != 0
    }

    pub(super) fn has_components(&self) -> bool {
        self.weekday != 0
            || self.era != 0
            || self.year != 0
            || self.month != 0
            || self.day != 0
            || self.day_period != 0
            || self.hour != 0
            || self.minute != 0
            || self.second != 0
            || self.frac_digits != 0
            || self.tz_name != 0
    }

    pub(super) fn has_time(&self) -> bool {
        self.time_style != 0 || self.hour != 0 || self.minute != 0 || self.second != 0 || self.frac_digits != 0 || self.day_period != 0
    }

    pub(super) fn pack(&self) -> f64 {
        let mut bits: u64 = 0;
        let fields: [(u8, u32); 15] = [
            (self.date_style, 3),
            (self.time_style, 3),
            (self.weekday, 2),
            (self.era, 2),
            (self.year, 2),
            (self.month, 3),
            (self.day, 2),
            (self.day_period, 2),
            (self.hour, 2),
            (self.minute, 2),
            (self.second, 2),
            (self.frac_digits, 2),
            (self.tz_name, 3),
            (self.hour_cycle, 3),
            (self.is_default, 1),
        ];
        for (val, width) in fields {
            bits = (bits << width) | u64::from(val);
        }
        bits as f64
    }

    pub(super) fn unpack(value: f64) -> Self {
        let mut bits = value as u64;
        let mut take = |w: u32| -> u8 {
            let v = (bits & ((1 << w) - 1)) as u8;
            bits >>= w;
            v
        };
        let is_default = take(1);
        let hour_cycle = take(3);
        let tz_name = take(3);
        let frac_digits = take(2);
        let second = take(2);
        let minute = take(2);
        let hour = take(2);
        let day_period = take(2);
        let day = take(2);
        let month = take(3);
        let year = take(2);
        let era = take(2);
        let weekday = take(2);
        let time_style = take(3);
        let date_style = take(3);
        Config {
            date_style, time_style, weekday, era, year, month, day, day_period, hour, minute, second, frac_digits, tz_name, hour_cycle, is_default,
        }
    }

    /// Expands `dateStyle` / `timeStyle` into effective component settings for formatting.
    pub(super) fn effective(&self) -> Config {
        if self.date_style == 0 && self.time_style == 0 {
            return *self;
        }
        let mut c = *self;
        match self.date_style {
            1 => { c.weekday = 3; c.year = 1; c.month = 5; c.day = 1; } // full
            2 => { c.year = 1; c.month = 5; c.day = 1; }                // long
            3 => { c.year = 1; c.month = 4; c.day = 1; }                // medium
            4 => { c.year = 2; c.month = 1; c.day = 1; }                // short
            _ => {}
        }
        match self.time_style {
            1 => { c.hour = 1; c.minute = 2; c.second = 2; c.tz_name = 2; } // full
            2 => { c.hour = 1; c.minute = 2; c.second = 2; c.tz_name = 1; } // long
            3 => { c.hour = 1; c.minute = 2; c.second = 2; }                // medium
            4 => { c.hour = 1; c.minute = 2; }                              // short
            _ => {}
        }
        c
    }
}

/// Computes `(offset_ms, short_tz_name, long_tz_name)` for `time_ms` in `tz` (`None` = host local zone).
pub(super) fn zone_info<S: Store>(
    cx: &Scope<'_, S>,
    time_ms: i64,
    tz: Option<&str>,
) -> Result<(i64, String, String), Halt> {
    let Some(tz) = tz else {
        let (off, name) = cx.zone(time_ms, Side::Utc, |z| (i64::from(z.offset), z.name.to_string()))?;
        let short = if off == 0 { "UTC".to_owned() } else { format_gmt_offset(off, false) };
        return Ok((off, short, name));
    };
    if tz == "UTC" {
        return Ok((0, "UTC".to_owned(), "Coordinated Universal Time".to_owned()));
    }
    if let Some(off) = parse_fixed_offset_ms(tz) {
        let short = format_gmt_offset(off, false);
        let long = format_gmt_offset(off, true);
        return Ok((off, short, long));
    }
    if let Some(rest) = tz.strip_prefix("Etc/GMT") {
        // POSIX sign inversion: Etc/GMT+5 is UTC-5.
        let sign: i64 = if rest.starts_with('+') { -1 } else { 1 };
        let hours: i64 = rest[1..].parse().unwrap_or(0);
        let off = sign * hours * 3_600_000;
        return Ok((off, format_gmt_offset(off, false), format_gmt_offset(off, true)));
    }
    let (fallback_off, short, long) = named_zone_offset(tz, time_ms);
    let provider = crate::temporal::tz_provider();
    if let Ok(tzone) = temporal_rs::TimeZone::try_from_identifier_str_with_provider(tz, &provider) {
        if let Ok(inst) = temporal_rs::Instant::try_new(i128::from(time_ms) * 1_000_000) {
            if let Ok(zdt) = inst.to_zoned_date_time_iso_with_provider(tzone, &provider) {
                let off = (zdt.offset_nanoseconds() / 1_000_000) as i64;
                if off == fallback_off && short != "UTC" {
                    return Ok((off, short.to_owned(), long.to_owned()));
                }
                return Ok((off, format_gmt_offset(off, false), format_gmt_offset(off, true)));
            }
        }
    }
    Ok((fallback_off, short.to_owned(), long.to_owned()))
}

fn parse_fixed_offset_ms(tz: &str) -> Option<i64> {
    let b = tz.as_bytes();
    if b.len() != 6 || (b[0] != b'+' && b[0] != b'-') || b[3] != b':' {
        return None;
    }
    let hh: i64 = tz[1..3].parse().ok()?;
    let mm: i64 = tz[4..6].parse().ok()?;
    let sign = if b[0] == b'-' { -1 } else { 1 };
    Some(sign * (hh * 60 + mm) * 60_000)
}

fn format_gmt_offset(offset_ms: i64, long: bool) -> String {
    if offset_ms == 0 && !long {
        return "GMT".to_owned();
    }
    let sign = if offset_ms < 0 { '-' } else { '+' };
    let mins = (offset_ms / 60_000).abs();
    let (h, m) = (mins / 60, mins % 60);
    if long {
        format!("GMT{sign}{h:02}:{m:02}")
    } else if m == 0 {
        format!("GMT{sign}{h}")
    } else {
        format!("GMT{sign}{h}:{m:02}")
    }
}

/// US DST: second Sunday of March 02:00 local -> first Sunday of November 02:00 local.
fn is_us_dst(utc_ms: i64, std_off_ms: i64) -> bool {
    let local = utc_ms + std_off_ms;
    let (y, m, _) = year_month_day(local.div_euclid(DAY));
    if m < 3 || m > 11 { return false; }
    if m > 3 && m < 11 { return true; }
    let mar1 = day_number(y, 3, 1);
    let mar_sun2 = mar1 + ((7 - weekday(mar1)) % 7) + 7;
    let start_utc = mar_sun2 * DAY + 2 * 3_600_000 - std_off_ms;
    let nov1 = day_number(y, 11, 1);
    let nov_sun1 = nov1 + ((7 - weekday(nov1)) % 7);
    let end_utc = nov_sun1 * DAY + 3_600_000 - std_off_ms;
    utc_ms >= start_utc && utc_ms < end_utc
}

/// EU DST: last Sunday of March 01:00 UTC -> last Sunday of October 01:00 UTC.
fn is_eu_dst(utc_ms: i64) -> bool {
    let (y, m, _) = year_month_day(utc_ms.div_euclid(DAY));
    if m < 3 || m > 10 { return false; }
    if m > 3 && m < 10 { return true; }
    let mar31 = day_number(y, 3, 31);
    let mar_last_sun = mar31 - weekday(mar31);
    let start_utc = mar_last_sun * DAY + 3_600_000;
    let oct31 = day_number(y, 10, 31);
    let oct_last_sun = oct31 - weekday(oct31);
    let end_utc = oct_last_sun * DAY + 3_600_000;
    utc_ms >= start_utc && utc_ms < end_utc
}

fn named_zone_offset(tz: &str, utc_ms: i64) -> (i64, &'static str, &'static str) {
    const H: i64 = 3_600_000;
    match tz {
        "America/New_York" | "America/Detroit" | "America/Toronto" | "America/Indianapolis" => {
            if is_us_dst(utc_ms, -5 * H) { (-4 * H, "EDT", "Eastern Daylight Time") } else { (-5 * H, "EST", "Eastern Standard Time") }
        }
        "America/Chicago" | "America/Winnipeg" => {
            if is_us_dst(utc_ms, -6 * H) { (-5 * H, "CDT", "Central Daylight Time") } else { (-6 * H, "CST", "Central Standard Time") }
        }
        "America/Denver" | "America/Edmonton" => {
            if is_us_dst(utc_ms, -7 * H) { (-6 * H, "MDT", "Mountain Daylight Time") } else { (-7 * H, "MST", "Mountain Standard Time") }
        }
        "America/Phoenix" => (-7 * H, "MST", "Mountain Standard Time"),
        "America/Los_Angeles" | "America/Vancouver" => {
            if is_us_dst(utc_ms, -8 * H) { (-7 * H, "PDT", "Pacific Daylight Time") } else { (-8 * H, "PST", "Pacific Standard Time") }
        }
        "America/Anchorage" => {
            if is_us_dst(utc_ms, -9 * H) { (-8 * H, "AKDT", "Alaska Daylight Time") } else { (-9 * H, "AKST", "Alaska Standard Time") }
        }
        "Pacific/Honolulu" => (-10 * H, "HST", "Hawaii-Aleutian Standard Time"),
        "Europe/London" | "Europe/Dublin" => {
            if is_eu_dst(utc_ms) { (H, "BST", "British Summer Time") } else { (0, "GMT", "Greenwich Mean Time") }
        }
        "Europe/Berlin" | "Europe/Paris" | "Europe/Rome" | "Europe/Madrid" | "Europe/Amsterdam" | "Europe/Zurich" | "Europe/Stockholm" | "Europe/Vienna" | "Europe/Warsaw" | "Europe/Prague" => {
            if is_eu_dst(utc_ms) { (2 * H, "CEST", "Central European Summer Time") } else { (H, "CET", "Central European Standard Time") }
        }
        "Europe/Athens" | "Europe/Helsinki" | "Europe/Bucharest" | "Europe/Kiev" => {
            if is_eu_dst(utc_ms) { (3 * H, "EEST", "Eastern European Summer Time") } else { (2 * H, "EET", "Eastern European Standard Time") }
        }
        "Europe/Moscow" | "Europe/Istanbul" => (3 * H, "GMT+3", "Moscow Standard Time"),
        "Asia/Dubai" => (4 * H, "GMT+4", "Gulf Standard Time"),
        "Asia/Calcutta" => (5 * H + 1_800_000, "IST", "India Standard Time"),
        "Asia/Bangkok" | "Asia/Saigon" | "Asia/Jakarta" => (7 * H, "GMT+7", "Indochina Time"),
        "Asia/Shanghai" | "Asia/Hong_Kong" | "Asia/Taipei" | "Asia/Singapore" | "Australia/Perth" => (8 * H, "GMT+8", "China Standard Time"),
        "Asia/Tokyo" => (9 * H, "JST", "Japan Standard Time"),
        "Asia/Seoul" => (9 * H, "KST", "Korean Standard Time"),
        "Australia/Sydney" | "Australia/Melbourne" => (10 * H, "AEST", "Australian Eastern Standard Time"),
        "Pacific/Auckland" => (12 * H, "NZST", "New Zealand Standard Time"),
        "America/Sao_Paulo" | "America/Buenos_Aires" => (-3 * H, "GMT-3", "Brasilia Standard Time"),
        _ => (0, "UTC", "Coordinated Universal Time"),
    }
}

const WEEKDAYS_LONG: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const WEEKDAYS_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const WEEKDAYS_NARROW: [&str; 7] = ["S", "M", "T", "W", "T", "F", "S"];
const MONTHS_LONG: [&str; 12] = [
    "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December",
];
const MONTHS_SHORT: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const MONTHS_NARROW: [&str; 12] = ["J", "F", "M", "A", "M", "J", "J", "A", "S", "O", "N", "D"];

/// Formats `time_ms` into a list of `(part_type, value)` pairs.
pub(super) fn format_parts<S: Store>(
    cx: &Scope<'_, S>,
    cfg: Config,
    tz: Option<&str>,
    time_ms: i64,
) -> Result<Vec<(&'static str, String)>, Halt> {
    let eff = cfg.effective();
    let (offset_ms, short_tz, long_tz) = zone_info(cx, time_ms, tz)?;
    let local = time_ms + offset_ms;
    let day_num = local.div_euclid(DAY);
    let tod = local.rem_euclid(DAY);
    let (year, month, day) = year_month_day(day_num);
    let wd = weekday(day_num) as usize;
    let hour24 = (tod / 3_600_000) as u32;
    let minute = ((tod / 60_000) % 60) as u32;
    let second = ((tod / 1_000) % 60) as u32;
    let ms = (tod % 1_000) as u32;

    let mut parts: Vec<(&'static str, String)> = Vec::new();
    let need_date_sep = append_date_parts(&mut parts, eff, year, month, day, wd);
    append_time_parts(&mut parts, cfg, eff, need_date_sep, hour24, minute, second, ms);

    if eff.tz_name != 0 {
        if !parts.is_empty() {
            parts.push(("literal", " ".to_owned()));
        }
        let label = match eff.tz_name {
            1 | 5 => short_tz,
            2 | 6 => long_tz,
            3 => format_gmt_offset(offset_ms, false),
            _ => format_gmt_offset(offset_ms, true),
        };
        parts.push(("timeZoneName", label));
    }

    Ok(parts)
}

fn append_date_parts(
    parts: &mut Vec<(&'static str, String)>,
    eff: Config,
    year: i64,
    month: i64,
    day: i64,
    wd: usize,
) -> bool {
    let mut need_date_sep = false;
    if eff.weekday != 0 {
        let w = match eff.weekday {
            1 => WEEKDAYS_NARROW[wd],
            2 => WEEKDAYS_SHORT[wd],
            _ => WEEKDAYS_LONG[wd],
        };
        parts.push(("weekday", w.to_owned()));
        if eff.month != 0 || eff.day != 0 || eff.year != 0 || eff.era != 0 {
            parts.push(("literal", ", ".to_owned()));
        }
        need_date_sep = true;
    }

    let numeric_date = matches!(eff.month, 1 | 2) && eff.era == 0;
    if numeric_date {
        if eff.month != 0 {
            let s = if eff.month == 2 { format!("{month:02}") } else { format!("{month}") };
            parts.push(("month", s));
            need_date_sep = true;
        }
        if eff.day != 0 {
            if eff.month != 0 { parts.push(("literal", "/".to_owned())); }
            let s = if eff.day == 2 { format!("{day:02}") } else { format!("{day}") };
            parts.push(("day", s));
            need_date_sep = true;
        }
        if eff.year != 0 {
            if eff.month != 0 || eff.day != 0 { parts.push(("literal", "/".to_owned())); }
            parts.push(("year", format_year(year, eff.year == 2, eff.era != 0)));
            need_date_sep = true;
        }
    } else {
        if eff.month != 0 {
            let s = match eff.month {
                1 => format!("{month}"),
                2 => format!("{month:02}"),
                3 => MONTHS_NARROW[month as usize - 1].to_owned(),
                4 => MONTHS_SHORT[month as usize - 1].to_owned(),
                _ => MONTHS_LONG[month as usize - 1].to_owned(),
            };
            parts.push(("month", s));
            need_date_sep = true;
        }
        if eff.day != 0 {
            if eff.month != 0 { parts.push(("literal", " ".to_owned())); }
            let s = if eff.day == 2 { format!("{day:02}") } else { format!("{day}") };
            parts.push(("day", s));
            need_date_sep = true;
        }
        if eff.year != 0 {
            if eff.day != 0 && eff.month != 0 {
                parts.push(("literal", ", ".to_owned()));
            } else if eff.month != 0 || eff.day != 0 {
                parts.push(("literal", " ".to_owned()));
            }
            parts.push(("year", format_year(year, eff.year == 2, eff.era != 0)));
            need_date_sep = true;
        }
        if eff.era != 0 {
            if eff.year != 0 || eff.month != 0 || eff.day != 0 {
                parts.push(("literal", " ".to_owned()));
            }
            let era = match (year <= 0, eff.era) {
                (true, 1) => "B",
                (true, 2) => "BC",
                (true, _) => "Before Christ",
                (false, 1) => "A",
                (false, 2) => "AD",
                (false, _) => "Anno Domini",
            };
            parts.push(("era", era.to_owned()));
            need_date_sep = true;
        }
    }
    need_date_sep
}

#[allow(clippy::too_many_arguments)]
fn append_time_parts(
    parts: &mut Vec<(&'static str, String)>,
    cfg: Config,
    eff: Config,
    need_date_sep: bool,
    hour24: u32,
    minute: u32,
    second: u32,
    ms: u32,
) {
    let has_clock = eff.hour != 0 || eff.minute != 0 || eff.second != 0 || eff.frac_digits != 0 || eff.day_period != 0;
    if has_clock && need_date_sep {
        let sep = if cfg.date_style == 1 || cfg.date_style == 2 { " at " } else { ", " };
        parts.push(("literal", sep.to_owned()));
    }

    let hc = if eff.hour_cycle != 0 { eff.hour_cycle } else { 2 };
    let is_12h = matches!(hc, 1 | 2);
    if eff.hour != 0 {
        let shown_h = match hc {
            1 => hour24 % 12,
            2 => { let h = hour24 % 12; if h == 0 { 12 } else { h } }
            4 => if hour24 == 0 { 24 } else { hour24 },
            _ => hour24,
        };
        let s = if eff.hour == 2 || (hc == 3 && (eff.minute != 0 || eff.second != 0)) {
            format!("{shown_h:02}")
        } else {
            format!("{shown_h}")
        };
        parts.push(("hour", s));
    }
    if eff.minute != 0 {
        if eff.hour != 0 { parts.push(("literal", ":".to_owned())); }
        let s = if eff.minute == 2 || eff.hour != 0 { format!("{minute:02}") } else { format!("{minute}") };
        parts.push(("minute", s));
    }
    if eff.second != 0 {
        if eff.hour != 0 || eff.minute != 0 { parts.push(("literal", ":".to_owned())); }
        let s = if eff.second == 2 || eff.minute != 0 { format!("{second:02}") } else { format!("{second}") };
        parts.push(("second", s));
    }
    if eff.frac_digits != 0 {
        if eff.second != 0 || eff.minute != 0 || eff.hour != 0 {
            parts.push(("literal", ".".to_owned()));
        }
        let s = match eff.frac_digits {
            1 => format!("{}", ms / 100),
            2 => format!("{:02}", ms / 10),
            _ => format!("{ms:03}"),
        };
        parts.push(("fractionalSecond", s));
    }
    if eff.day_period != 0 {
        if eff.hour != 0 || eff.minute != 0 || eff.second != 0 {
            parts.push(("literal", " ".to_owned()));
        }
        parts.push(("dayPeriod", day_period_label(hour24, eff.day_period).to_owned()));
    } else if eff.hour != 0 && is_12h {
        parts.push(("literal", " ".to_owned()));
        parts.push(("dayPeriod", if hour24 < 12 { "AM" } else { "PM" }.to_owned()));
    }
}

fn format_year(year: i64, two_digit: bool, has_era: bool) -> String {
    let display = if has_era && year <= 0 { 1 - year } else { year };
    if two_digit {
        format!("{:02}", display.rem_euclid(100))
    } else {
        format!("{display}")
    }
}

fn day_period_label(hour24: u32, width: u8) -> &'static str {
    match (hour24, width) {
        (0..=5, 3) => "at night",
        (6..=11, 3) => "in the morning",
        (12..=17, 3) => "in the afternoon",
        (18..=20, 3) => "in the evening",
        (_, 3) => "at night",
        (0..=5, _) => "at night",
        (6..=11, _) => "in the morning",
        (12..=17, _) => "in the afternoon",
        _ => "in the evening",
    }
}
