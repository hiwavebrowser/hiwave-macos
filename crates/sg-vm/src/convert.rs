//! The language's conversions between numbers and strings.
use std::fmt::Write as _;

/// `ToInt32`.
pub fn to_int32(d: f64) -> i32 {
    let i = d as i32;
    if f64::from(i) == d {
        return i;
    }
    if !d.is_finite() {
        return 0;
    }
    // The remainder is exact and below 2^32 in magnitude.
    (d.trunc() % 4_294_967_296.0) as i64 as i32
}

/// The most code units a string can have, which is V8's limit on a 64-bit machine: making a longer one is a
/// `RangeError`, "Invalid string length".
pub const MAX_STRING_LENGTH: usize = (1 << 29) - 24;

/// Whether a string of `length` units can be made: `None` is a length too long to count.
pub fn string_fits(length: Option<usize>) -> bool {
    length.is_some_and(|n| n <= MAX_STRING_LENGTH)
}

/// `Number::toString` in base 10.
pub fn number_to_string(d: f64) -> String {
    if d.is_nan() {
        return "NaN".to_owned();
    }
    if d.is_infinite() {
        return if d > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    if d == 0.0 {
        return "0".to_owned();
    }
    // The shortest digits that read back as `d`: "d.ddde±x".
    let text = format!("{:e}", d.abs());
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let digits = even_at_a_tie(d.abs(), digits, exponent);
    let k = digits.len() as i32;
    let n = exponent.parse::<i32>().unwrap_or(0) + 1;
    let mut out = String::new();
    if d < 0.0 {
        out.push('-');
    }
    if k <= n && n <= 21 {
        out.push_str(&digits);
        (k..n).for_each(|_| out.push('0'));
    } else if 0 < n && n <= 21 {
        let (whole, part) = digits.split_at(n as usize);
        let _ = write!(out, "{whole}.{part}");
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        (n..0).for_each(|_| out.push('0'));
        out.push_str(&digits);
    } else {
        let (first, rest) = digits.split_at(1);
        out.push_str(first);
        if !rest.is_empty() {
            let _ = write!(out, ".{rest}");
        }
        let _ = write!(out, "e{}{}", if n > 0 { '+' } else { '-' }, (n - 1).abs());
    }
    out
}

/// `digits` are the shortest that read back as `d`, with the decimal exponent `exponent` of the first. Where `d` lies
/// exactly half way between two such runs of digits, V8 writes the one whose last digit is even, and the formatter
/// that made `digits` the upper one. The answer is the run to write.
fn even_at_a_tie(d: f64, digits: String, exponent: &str) -> String {
    let k = digits.len();
    // `d` to one digit more. Only a number that is exactly its shortest digits and a five can be half way.
    let longer = format!("{:.*e}", k, d);
    let (mantissa, longer_exponent) = longer.split_once('e').unwrap_or((&longer, "0"));
    if !mantissa.ends_with('5') || longer_exponent != exponent {
        return digits;
    }
    // Rounded to that length it ends in a five; exactly so only if every digit after is a zero. A double has at
    // most 767 significant digits.
    let exact = format!("{:.800e}", d);
    let all: String = exact.split_once('e').map_or("", |(m, _)| m).chars().filter(|c| *c != '.').collect();
    if all.len() <= k + 1 || all.as_bytes()[k] != b'5' || all.bytes().skip(k + 1).any(|b| b != b'0') {
        return digits;
    }
    let below = &all[..k];
    let last = below.as_bytes()[k - 1];
    let reads_back = |run: &str| format!("{}e{}", run, exponent.parse::<i32>().unwrap_or(0) - (k as i32 - 1)).parse::<f64>() == Ok(d);
    if (last - b'0') % 2 == 0 && reads_back(below) {
        below.to_owned()
    } else {
        digits
    }
}

/// Whether `c` is white space or a line terminator of the language (`StrWhiteSpaceChar`).
pub fn is_space(c: char) -> bool {
    matches!(c, '\u{9}'..='\u{D}' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}')
}

/// `StringToNumber`.
pub fn string_to_number(units: &[u16]) -> f64 {
    let Ok(text) = String::from_utf16(units) else { return f64::NAN };
    let s = text.trim_matches(is_space);
    if s.is_empty() {
        return 0.0;
    }
    let bytes = s.as_bytes();
    if bytes.len() > 2 && bytes[0] == b'0' {
        let radix = match bytes[1] {
            b'x' | b'X' => 16,
            b'o' | b'O' => 8,
            b'b' | b'B' => 2,
            _ => 10,
        };
        if radix != 10 {
            return parse_radix(&bytes[2..], radix);
        }
    }
    match s {
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        // Rust also reads "inf" and "nan", which are not numbers here.
        _ if bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')) => s.parse().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

/// Digits in a power-of-two base, rounded to nearest with ties to even.
fn parse_radix(digits: &[u8], radix: u32) -> f64 {
    let bits = radix.trailing_zeros();
    let (mut value, mut dropped, mut sticky) = (0u64, 0i32, false);
    for &b in digits {
        let Some(digit) = char::from(b).to_digit(radix) else { return f64::NAN };
        if value >> (63 - bits) == 0 {
            value = value << bits | u64::from(digit);
        } else {
            dropped = dropped.saturating_add(bits as i32);
            sticky |= digit != 0;
        }
    }
    // More than 53 bits are kept, so a set low bit only breaks a tie.
    (value | u64::from(sticky)) as f64 * 2f64.powi(dropped)
}
