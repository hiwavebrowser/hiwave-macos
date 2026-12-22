//! `rgb()` / `rgba()` / `hsl()` / `hsla()` in both CSS Color 4 forms:
//!
//! - modern: `rgb(70 31 140 / 60%)` — space-separated channels, an optional
//!   `/ alpha`, numbers and percentages mixed freely, `none` for 0;
//! - legacy: `rgba(70, 31, 140, 0.6)` — commas, no `/`, no `none`, the
//!   three rgb channels all numbers or all percentages, and hsl's
//!   saturation and lightness percentages.
//!
//! As in Chromium 143, the first separator that is a comma makes the whole
//! function legacy (`rgb(1 2, 3)` is legacy; `rgb(1, 2 3)` is invalid).
//! Channels clamp to 0..=255 and round; alpha clamps to 0..=1; numbers out
//! of range clamp rather than refuse. The math functions (`math.rs`) work in
//! any slot. Comments are skipped.
//!
//! A refusal is either a grammar error this parser is sure of, or something
//! valid CSS it does not read yet (relative colour `rgb(from …)`,
//! `sibling-index()`, ...). [`is_unreadable_color_function`] tells the two apart, so a
//! shorthand is dropped only for the first.
//! The checked answers are Chromium 143's (see `color_syntax_tests.rs`).

use crate::math::Value;
use crate::{Color, Length};

/// One argument slot's value.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Arg {
    Number(f32),
    Percent(f32),
    /// An angle in degrees (hue only).
    Degrees(f32),
    None,
}

/// `rgb(`/`rgba(`/`hsl(`/`hsla(` and what is inside the parentheses.
fn split_function(value: &str) -> Option<(bool, &str)> {
    let (is_hsl, rest) = if let Some(r) = value.strip_prefix("rgba(") {
        (false, r)
    } else if let Some(r) = value.strip_prefix("rgb(") {
        (false, r)
    } else if let Some(r) = value.strip_prefix("hsla(") {
        (true, r)
    } else if let Some(r) = value.strip_prefix("hsl(") {
        (true, r)
    } else {
        return None;
    };
    // An unclosed function at the end of a value closes itself.
    Some((is_hsl, rest.strip_suffix(')').unwrap_or(rest)))
}

/// Whether a lowercase `rgb()`/`hsl()` this parser refuses may still be a
/// valid colour it does not read yet: relative colour (`rgb(from red r g
/// b)`) or a nested function it does not evaluate (`sibling-index()`, ...).
/// Such a value must not drop a shorthand; a plain grammar error must.
pub fn is_unreadable_color_function(value: &str) -> bool {
    let Some((_, inner)) = split_function(value) else {
        return false;
    };
    if parse_color_function(value).is_some() {
        return false;
    }
    let inner = strip_comments(inner);
    inner.trim_start().starts_with("from") || inner.contains('(')
}

fn strip_comments(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains("/*") {
        return s.into();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find("/*") {
        out.push_str(&rest[..at]);
        out.push(' ');
        rest = match rest[at + 2..].find("*/") {
            Some(end) => &rest[at + 2 + end + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out.into()
}

/// Parse a lowercase `rgb(`/`rgba(`/`hsl(`/`hsla(` function, or `None`.
pub(crate) fn parse_color_function(value: &str) -> Option<Color> {
    let (is_hsl, inner) = split_function(value)?;
    let inner = strip_comments(inner);
    let tokens = tokenize(&inner)?;

    // channel [sep] channel [sep] channel [, alpha | / alpha]: the first
    // comma makes it legacy, after which every separator must be a comma.
    let mut legacy = false;
    let mut args = Vec::new();
    let mut alpha = None;
    let mut i = 0;
    let arg_at = |i: usize| match tokens.get(i) {
        Some(Tok::Arg(s)) => Some(*s),
        _ => None,
    };
    for n in 0..3 {
        args.push(arg_at(i)?);
        i += 1;
        if n < 2 {
            match tokens.get(i) {
                Some(Tok::Comma) => {
                    legacy = true;
                    i += 1;
                }
                Some(Tok::Arg(_)) if !legacy => {}
                _ => return None,
            }
        }
    }
    match tokens.get(i) {
        None => {}
        Some(Tok::Comma) if legacy => {
            alpha = Some(arg_at(i + 1)?);
            i += 2;
        }
        Some(Tok::Slash) if !legacy => {
            alpha = Some(arg_at(i + 1)?);
            i += 2;
        }
        _ => return None,
    }
    if i != tokens.len() {
        return None;
    }

    let arg = |s: &str| {
        let a = parse_arg(s)?;
        // `none` is modern-syntax only.
        if legacy && a == Arg::None {
            return None;
        }
        Some(a)
    };
    let alpha = match alpha {
        None => 1.0,
        Some(s) => {
            let a = match arg(s)? {
                Arg::Number(n) => n,
                Arg::Percent(p) => p / 100.0,
                Arg::None => 0.0,
                Arg::Degrees(_) => return None,
            };
            if a.is_nan() {
                0.0
            } else {
                a.clamp(0.0, 1.0)
            }
        }
    };

    if is_hsl {
        let hue = match arg(args[0])? {
            Arg::Number(n) | Arg::Degrees(n) => n as f64,
            Arg::None => 0.0,
            Arg::Percent(_) => return None,
        };
        let hue = if hue.is_finite() { hue } else { 0.0 };
        // Saturation and lightness: percentages, or (modern only) bare
        // numbers meaning the same.
        let pct = |s: &str| match arg(s)? {
            // In f64: `90%` as f32 / 100 is 0.89999998, a hair under the .5
            // that Chromium rounds up (230 for hsl(0 0% 90%)).
            Arg::Percent(p) => Some(p as f64 / 100.0),
            Arg::Number(p) if !legacy => Some(p as f64 / 100.0),
            Arg::None => Some(0.0),
            _ => None,
        };
        let (s, l) = (pct(args[1])?, pct(args[2])?);
        let finite = |v: f64| if v.is_nan() { 0.0 } else { v };
        let (r, g, b) = crate::hsl_to_rgb(hue, finite(s), finite(l));
        return Some(Color::new(r, g, b, alpha));
    }

    let channels = [arg(args[0])?, arg(args[1])?, arg(args[2])?];
    if legacy {
        let all_pct = channels.iter().all(|c| matches!(c, Arg::Percent(_)));
        let all_num = channels.iter().all(|c| matches!(c, Arg::Number(_)));
        if !all_pct && !all_num {
            return None;
        }
    }
    let mut rgb = [0u8; 3];
    for (out, c) in rgb.iter_mut().zip(channels) {
        let v = match c {
            Arg::Number(n) => n,
            Arg::Percent(p) => p * 255.0 / 100.0,
            Arg::None => 0.0,
            Arg::Degrees(_) => return None,
        };
        // NaN (`calc(NaN)`) is 0, as in Chromium.
        *out = if v.is_nan() {
            0
        } else {
            v.clamp(0.0, 255.0).round() as u8
        };
    }
    Some(Color::new(rgb[0], rgb[1], rgb[2], alpha))
}

/// Parse an absolute HWB color into the engine's sRGB paint representation.
pub(crate) fn parse_hwb(value: &str) -> Option<Color> {
    let inner = value.strip_prefix("hwb(")?;
    let inner = strip_comments(inner.strip_suffix(')').unwrap_or(inner));
    let tokens = tokenize(&inner)?;
    let (h, w, b, alpha) = match tokens.as_slice() {
        [Tok::Arg(h), Tok::Arg(w), Tok::Arg(b)] => (*h, *w, *b, 1.0),
        [Tok::Arg(h), Tok::Arg(w), Tok::Arg(b), Tok::Slash, Tok::Arg(a)] => {
            let alpha = match parse_arg(a)? {
                Arg::Number(n) => n,
                Arg::Percent(p) => p / 100.0,
                Arg::None => 0.0,
                Arg::Degrees(_) => return None,
            };
            (*h, *w, *b, alpha.max(0.0).min(1.0))
        }
        _ => return None,
    };
    let hue = match parse_arg(h)? {
        Arg::Number(n) | Arg::Degrees(n) if n.is_finite() => f64::from(n).rem_euclid(360.0) / 360.0,
        Arg::Number(_) | Arg::Degrees(_) | Arg::None => 0.0,
        Arg::Percent(_) => return None,
    };
    let percent = |token| match parse_arg(token)? {
        Arg::Percent(p) | Arg::Number(p) => Some(f64::from(p).max(0.0) / 100.0),
        Arg::None => Some(0.0),
        Arg::Degrees(_) => None,
    };
    let (white, black) = (percent(w)?, percent(b)?);
    let sum = white + black;
    let channel = |offset| {
        let level = if sum >= 1.0 {
            white / sum
        } else {
            crate::hue_to_rgb(0.0, 1.0, hue + offset) * (1.0 - sum) + white
        };
        (level * 255.0 + 1e-6).round() as u8
    };
    Some(Color::new(channel(1.0 / 3.0), channel(0.0), channel(-1.0 / 3.0), alpha))
}

#[derive(Debug)]
enum Tok<'a> {
    Arg(&'a str),
    Comma,
    Slash,
}

/// Split the function's inside into arguments and `,` / `/` separators,
/// keeping nested `( … )` (a `calc()`) whole.
fn tokenize(inner: &str) -> Option<Vec<Tok<'_>>> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start: Option<usize> = None;
    for (i, ch) in inner.char_indices() {
        if depth > 0 {
            match ch {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            continue;
        }
        let sep = match ch {
            ',' => Some(Tok::Comma),
            '/' => Some(Tok::Slash),
            c if c.is_whitespace() => None,
            '(' => {
                depth += 1;
                start.get_or_insert(i);
                continue;
            }
            ')' => return None,
            _ => {
                start.get_or_insert(i);
                continue;
            }
        };
        if let Some(s) = start.take() {
            out.push(Tok::Arg(&inner[s..i]));
        }
        if let Some(sep) = sep {
            out.push(sep);
        }
    }
    if depth != 0 {
        return None;
    }
    if let Some(s) = start {
        out.push(Tok::Arg(&inner[s..]));
    }
    Some(out)
}

fn parse_arg(s: &str) -> Option<Arg> {
    if s == "none" {
        return Some(Arg::None);
    }
    if s.contains('(') {
        return Some(match crate::math::evaluate(s)? {
            Value::Number(n) => Arg::Number(n as f32),
            Value::Length(Length::Percent(p)) => Arg::Percent(p),
            Value::Angle(a) => Arg::Degrees(a as f32),
            _ => return None,
        });
    }
    dimension(s)
}

/// A number, percentage or angle token.
fn dimension(s: &str) -> Option<Arg> {
    let split = s
        .find(|c: char| c.is_ascii_alphabetic() && c != 'e' || c == '%')
        .unwrap_or(s.len());
    // `1e2` is a number but `1em` is not; a trailing `e` belongs to a unit.
    let (num, unit) = s.split_at(split);
    let (num, unit) = match num.strip_suffix('e') {
        Some(n) if !unit.is_empty() => (n, &s[n.len()..]),
        _ => (num, unit),
    };
    let n = number(num)?;
    Some(match unit {
        "" => Arg::Number(n),
        "%" => Arg::Percent(n),
        "deg" => Arg::Degrees(n),
        "rad" => Arg::Degrees(n.to_degrees()),
        "grad" => Arg::Degrees(n * 9.0 / 10.0),
        "turn" => Arg::Degrees(n * 360.0),
        _ => return None,
    })
}

/// A CSS `<number>`: `[+-]? (digits [. digits] | . digits) [e [+-] digits]`.
/// `5.` and `1e` are not numbers (Chromium refuses `rgb(5. 0 0)`); one out
/// of f32 range clamps to it, as Chromium clamps `rgb(1e40 0 0)` to 255.
fn number(s: &str) -> Option<f32> {
    let b = s.as_bytes();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let digits = |i: &mut usize| {
        let start = *i;
        while b.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i > start
    };
    let int = digits(&mut i);
    if b.get(i) == Some(&b'.') {
        i += 1;
        if !digits(&mut i) {
            return None;
        }
    } else if !int {
        return None;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if !digits(&mut i) {
            return None;
        }
    }
    if i != b.len() {
        return None;
    }
    let n = s.parse::<f64>().ok()?;
    Some(n.clamp(-(f32::MAX as f64), f32::MAX as f64) as f32)
}

/// A `<number>`, plain or as a math function of numbers (`calc(1.25 / .875)`,
/// `max(1.2, 1.5)`). `None` for anything with a unit or a percentage.
pub fn parse_number_value(value: &str) -> Option<f32> {
    let value = value.trim().to_ascii_lowercase();
    number(&value).or_else(|| crate::math::number(&value))
}

/// A `<number [min,∞]>`: one written below `min` is invalid, a math function
/// below it is `min`.
pub fn parse_number_from(value: &str, min: f32) -> Option<f32> {
    let n = parse_number_value(value)?;
    (n >= min || value.trim_end().ends_with(')')).then_some(n.max(min))
}

/// An `<integer>`, plain or as a math function.
pub fn parse_integer_value(value: &str) -> Option<i32> {
    let value = value.trim();
    value.parse().ok().or_else(|| crate::math::integer(value))
}
