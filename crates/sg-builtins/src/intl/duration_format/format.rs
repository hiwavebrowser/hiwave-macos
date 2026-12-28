//! Formatting engine for `Intl.DurationFormat` (`PartitionDurationFormatPattern`).
use super::parse::DurationRecord;
use super::{Config, ALWAYS, DIGITAL, LONG, NARROW, NUMERIC, SHORT, TWO_DIGIT, UNIT_NAMES};

pub(super) struct Part {
    pub kind: &'static str,
    pub value: String,
    pub unit: Option<&'static str>,
}

pub(super) fn format_duration(cfg: Config, locale: &str, nu: &str, rec: &DurationRecord) -> Vec<Part> {
    let mut groups: Vec<(bool, Vec<Part>)> = Vec::new();
    let mut need_sign = rec.sign < 0;
    let mut hours_digital_shown = false;
    let mut i = 0usize;

    while i < 10 {
        let style = cfg.styles[i];
        let display = cfg.displays[i];
        let unit_tag = UNIT_NAMES[i].2;

        // Check if sub-second units fold into this unit as fractional digits.
        let combine_sub = matches!(i, 6 | 7 | 8) && cfg.styles[i + 1] == NUMERIC;
        if combine_sub {
            let (int_val, frac_num, frac_scale, skip_to) = combine_fractional(rec, i);
            let is_zero = int_val == 0 && frac_num == 0;
            if !is_zero || display == ALWAYS {
                let parts = format_unit_decimal(
                    int_val,
                    frac_num,
                    frac_scale,
                    style,
                    cfg.frac_digits,
                    unit_tag,
                    locale,
                    nu,
                    need_sign,
                );
                need_sign = false;
                let is_digital = matches!(style, NUMERIC | TWO_DIGIT);
                groups.push((is_digital, parts));
            }
            i = skip_to;
            continue;
        }

        let raw = rec.values[i];
        let abs_val = raw.abs();
        let is_digital = i >= 4 && i <= 6 && matches!(style, NUMERIC | TWO_DIGIT);

        // Spec rule: if hours was displayed in digital mode and seconds will be displayed in digital mode,
        // minutes must also be displayed even if 0 and minutesDisplay is "auto".
        let force_minutes = i == 5
            && hours_digital_shown
            && is_digital
            && will_display_seconds(cfg, rec);

        if abs_val != 0.0 || display == ALWAYS || force_minutes {
            let parts = format_unit_int(abs_val, style, unit_tag, locale, nu, need_sign);
            need_sign = false;
            if i == 4 && is_digital {
                hours_digital_shown = true;
            }
            groups.push((is_digital, parts));
        }
        i += 1;
    }

    join_groups(cfg.base_style, locale, groups)
}

fn will_display_seconds(cfg: Config, rec: &DurationRecord) -> bool {
    if !matches!(cfg.styles[6], NUMERIC | TWO_DIGIT) {
        return false;
    }
    if cfg.displays[6] == ALWAYS || rec.values[6] != 0.0 {
        return true;
    }
    cfg.styles[7] == NUMERIC && (rec.values[7] != 0.0 || rec.values[8] != 0.0 || rec.values[9] != 0.0)
}

fn combine_fractional(rec: &DurationRecord, start: usize) -> (u128, u128, u32, usize) {
    let int_val = rec.values[start].abs() as u128;
    match start {
        6 => {
            let ms = rec.values[7].abs() as u128;
            let us = rec.values[8].abs() as u128;
            let ns = rec.values[9].abs() as u128;
            let total = ms * 1_000_000 + us * 1_000 + ns;
            (int_val + total / 1_000_000_000, total % 1_000_000_000, 9, 10)
        }
        7 => {
            let us = rec.values[8].abs() as u128;
            let ns = rec.values[9].abs() as u128;
            let total = us * 1_000 + ns;
            (int_val + total / 1_000_000, total % 1_000_000, 6, 10)
        }
        _ => {
            let ns = rec.values[9].abs() as u128;
            (int_val + ns / 1_000, ns % 1_000, 3, 10)
        }
    }
}

fn format_unit_int(
    abs_val: f64,
    style: u8,
    unit_tag: &'static str,
    locale: &str,
    nu: &str,
    neg: bool,
) -> Vec<Part> {
    let mut parts = Vec::new();
    if neg {
        parts.push(Part { kind: "minusSign", value: "-".to_owned(), unit: Some(unit_tag) });
    }
    let int_str = format_integer_str(abs_val);
    let min_digits = if style == TWO_DIGIT { 2 } else { 1 };
    let padded = if int_str.len() < min_digits {
        format!("{}{int_str}", "0".repeat(min_digits - int_str.len()))
    } else {
        int_str
    };
    let use_grouping = !matches!(style, NUMERIC | TWO_DIGIT);
    push_integer_parts(&mut parts, &padded, use_grouping, locale, nu, unit_tag);
    if !matches!(style, NUMERIC | TWO_DIGIT) {
        let is_one = abs_val == 1.0;
        push_unit_suffix(&mut parts, unit_tag, style, is_one, locale);
    }
    parts
}

#[allow(clippy::too_many_arguments)]
fn format_unit_decimal(
    int_val: u128,
    frac_num: u128,
    frac_scale: u32,
    style: u8,
    frac_digits: Option<u8>,
    unit_tag: &'static str,
    locale: &str,
    nu: &str,
    neg: bool,
) -> Vec<Part> {
    let mut parts = Vec::new();
    if neg {
        parts.push(Part { kind: "minusSign", value: "-".to_owned(), unit: Some(unit_tag) });
    }
    let int_str = int_val.to_string();
    let min_digits = if style == TWO_DIGIT { 2 } else { 1 };
    let padded = if int_str.len() < min_digits {
        format!("{}{int_str}", "0".repeat(min_digits - int_str.len()))
    } else {
        int_str
    };
    let use_grouping = !matches!(style, NUMERIC | TWO_DIGIT);
    push_integer_parts(&mut parts, &padded, use_grouping, locale, nu, unit_tag);

    let full_frac = format!("{:0width$}", frac_num, width = frac_scale as usize);
    let frac_str = match frac_digits {
        Some(0) => String::new(),
        Some(d) => {
            let d = d as usize;
            if d <= full_frac.len() {
                full_frac[..d].to_owned()
            } else {
                format!("{full_frac}{}", "0".repeat(d - full_frac.len()))
            }
        }
        None => full_frac.trim_end_matches('0').to_owned(),
    };
    if !frac_str.is_empty() {
        let dec = decimal_sep(locale);
        parts.push(Part { kind: "decimal", value: dec.to_owned(), unit: Some(unit_tag) });
        parts.push(Part { kind: "fraction", value: translate_digits(&frac_str, nu), unit: Some(unit_tag) });
    }
    if !matches!(style, NUMERIC | TWO_DIGIT) {
        let is_one = int_val == 1 && frac_str.is_empty();
        push_unit_suffix(&mut parts, unit_tag, style, is_one, locale);
    }
    parts
}

fn format_integer_str(abs_val: f64) -> String {
    if abs_val <= (1u64 << 53) as f64 {
        (abs_val as u64).to_string()
    } else {
        format!("{abs_val:.0}")
    }
}

fn push_integer_parts(
    parts: &mut Vec<Part>,
    digits: &str,
    use_grouping: bool,
    locale: &str,
    nu: &str,
    unit_tag: &'static str,
) {
    if !use_grouping || digits.len() <= 3 {
        parts.push(Part { kind: "integer", value: translate_digits(digits, nu), unit: Some(unit_tag) });
        return;
    }
    let sep = group_sep(locale);
    let rem = digits.len() % 3;
    let mut pos = 0;
    if rem > 0 {
        parts.push(Part { kind: "integer", value: translate_digits(&digits[..rem], nu), unit: Some(unit_tag) });
        pos = rem;
    }
    while pos < digits.len() {
        if pos > 0 {
            parts.push(Part { kind: "group", value: sep.to_owned(), unit: Some(unit_tag) });
        }
        parts.push(Part {
            kind: "integer",
            value: translate_digits(&digits[pos..pos + 3], nu),
            unit: Some(unit_tag),
        });
        pos += 3;
    }
}

fn push_unit_suffix(parts: &mut Vec<Part>, unit_tag: &'static str, style: u8, one: bool, locale: &str) {
    let text = unit_label(unit_tag, style, one, locale);
    if let Some(rest) = text.strip_prefix(' ') {
        parts.push(Part { kind: "literal", value: " ".to_owned(), unit: Some(unit_tag) });
        parts.push(Part { kind: "unit", value: rest.to_owned(), unit: Some(unit_tag) });
    } else {
        parts.push(Part { kind: "unit", value: text.to_owned(), unit: Some(unit_tag) });
    }
}

fn unit_label(unit: &str, style: u8, one: bool, _locale: &str) -> &'static str {
    let (short_1, short_n, narrow, long_1, long_n) = match unit {
        "year" => (" yr", " yrs", "y", " year", " years"),
        "month" => (" mth", " mths", "m", " month", " months"),
        "week" => (" wk", " wks", "w", " week", " weeks"),
        "day" => (" day", " days", "d", " day", " days"),
        "hour" => (" hr", " hr", "h", " hour", " hours"),
        "minute" => (" min", " min", "m", " minute", " minutes"),
        "second" => (" sec", " sec", "s", " second", " seconds"),
        "millisecond" => (" ms", " ms", "ms", " millisecond", " milliseconds"),
        "microsecond" => (" μs", " μs", "μs", " microsecond", " microseconds"),
        _ => (" ns", " ns", "ns", " nanosecond", " nanoseconds"),
    };
    match style {
        LONG => if one { long_1 } else { long_n },
        NARROW => narrow,
        _ => if one { short_1 } else { short_n },
    }
}

fn join_groups(base_style: u8, locale: &str, groups: Vec<(bool, Vec<Part>)>) -> Vec<Part> {
    let mut elements: Vec<Vec<Part>> = Vec::new();
    let mut digital_buf: Vec<Part> = Vec::new();
    let time_sep = if locale.starts_with("fi") { "." } else { ":" };

    for (is_digital, mut parts) in groups {
        if is_digital {
            if !digital_buf.is_empty() {
                digital_buf.push(Part { kind: "literal", value: time_sep.to_owned(), unit: None });
            }
            digital_buf.append(&mut parts);
        } else {
            if !digital_buf.is_empty() {
                elements.push(std::mem::take(&mut digital_buf));
            }
            elements.push(parts);
        }
    }
    if !digital_buf.is_empty() {
        elements.push(digital_buf);
    }

    let list_sep = match (base_style, locale.split('-').next().unwrap_or("en")) {
        (NARROW, "ja") => "",
        (NARROW, "de") => ", ",
        (NARROW, _) => " ",
        (_, "ja") => " ",
        (SHORT | DIGITAL | LONG, _) => ", ",
        _ => ", ",
    };

    let mut out = Vec::new();
    for (idx, mut elem) in elements.into_iter().enumerate() {
        if idx > 0 && !list_sep.is_empty() {
            out.push(Part { kind: "literal", value: list_sep.to_owned(), unit: None });
        }
        out.append(&mut elem);
    }
    out
}

fn group_sep(locale: &str) -> &'static str {
    match locale.split('-').next().unwrap_or("en") {
        "de" => ".",
        "fr" => "\u{202f}",
        _ => ",",
    }
}

fn decimal_sep(locale: &str) -> &'static str {
    match locale.split('-').next().unwrap_or("en") {
        "de" | "fr" | "es" | "it" | "pt" | "nl" | "pl" | "ru" => ",",
        _ => ".",
    }
}

fn translate_digits(ascii: &str, nu: &str) -> String {
    let zero: Option<u32> = match nu {
        "latn" => return ascii.to_owned(),
        "arab" => Some(0x0660),
        "arabext" => Some(0x06F0),
        "beng" => Some(0x09E6),
        "deva" => Some(0x0966),
        "fullwide" => Some(0xFF10),
        "gujr" => Some(0x0AE6),
        "guru" => Some(0x0A66),
        "khmr" => Some(0x17E0),
        "knda" => Some(0x0CE6),
        "laoo" => Some(0x0ED0),
        "mlym" => Some(0x0D66),
        "mymr" => Some(0x1040),
        "orya" => Some(0x0B66),
        "tamldec" => Some(0x0BE6),
        "telu" => Some(0x0C66),
        "thai" => Some(0x0E50),
        "tibt" => Some(0x0F20),
        _ => None,
    };
    let Some(base) = zero else {
        return ascii.to_owned();
    };
    ascii
        .bytes()
        .map(|b| {
            if b.is_ascii_digit() {
                char::from_u32(base + u32::from(b - b'0')).unwrap_or(b as char)
            } else {
                b as char
            }
        })
        .collect()
}
