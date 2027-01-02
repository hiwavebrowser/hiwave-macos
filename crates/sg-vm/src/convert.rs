//! The language's conversions between numbers and strings.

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
    with_number_text(d, |text| text.iter().map(|c| char::from(*c)).collect())
}

/// Lends `f` the text `number_to_string` gives, in ASCII, without making a string.
pub fn with_number_text<R>(d: f64, f: impl FnOnce(&[u8]) -> R) -> R {
    // Below 2^53 the doubles are at most one apart, so the fewest digits that read back as a whole number are its own.
    let whole = d.abs() as u64;
    if whole < 1 << 53 && whole as f64 == d.abs() {
        return with_digits(d < 0.0, whole, f);
    }
    // The fewest digits that read back as `d`, laid out as the language says. Where `d` lies exactly half way between
    // two such runs of digits it is the one whose last digit is even, as in V8.
    f(ryu_js::Buffer::new().format(d).as_bytes())
}

/// The numbers 0 to 99 in two digits each.
const PAIRS: &[u8; 200] = b"\
    0001020304050607080910111213141516171819\
    2021222324252627282930313233343536373839\
    4041424344454647484950515253545556575859\
    6061626364656667686970717273747576777879\
    8081828384858687888990919293949596979899";

/// Lends `f` the decimal digits of `n`, after a minus sign when it is `negative`.
fn with_digits<R>(negative: bool, mut n: u64, f: impl FnOnce(&[u8]) -> R) -> R {
    // The most digits a `u64` has, and the sign.
    let mut text = [0; 21];
    let mut at = text.len();
    loop {
        let pair = (n % 100) as usize * 2;
        n /= 100;
        at -= 2;
        text[at..at + 2].copy_from_slice(&PAIRS[pair..pair + 2]);
        if n == 0 {
            // The first pair can be one digit with a zero before it.
            at += usize::from(pair < 20);
            break;
        }
    }
    if negative {
        at -= 1;
        text[at] = b'-';
    }
    f(&text[at..])
}

/// Whether `c` is white space or a line terminator of the language (`StrWhiteSpaceChar`).
pub fn is_space(c: char) -> bool {
    matches!(c, '\u{9}'..='\u{D}' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}')
}

/// `StringToNumber`.
pub fn string_to_number(units: &[u16]) -> f64 {
    // Trim language whitespace without allocating a `String`.
    let mut start = 0usize;
    let mut end = units.len();
    while start < end && units[start] <= 0x7F && is_space(char::from(units[start] as u8)) {
        start += 1;
    }
    while start < end
        && units[start] > 0x7F
        && char::from_u32(u32::from(units[start])).is_some_and(is_space)
    {
        start += 1;
    }
    while end > start && units[end - 1] <= 0x7F && is_space(char::from(units[end - 1] as u8)) {
        end -= 1;
    }
    while end > start
        && units[end - 1] > 0x7F
        && char::from_u32(u32::from(units[end - 1])).is_some_and(is_space)
    {
        end -= 1;
    }
    let units = &units[start..end];
    if units.is_empty() {
        return 0.0;
    }
    // A number is ASCII. Anything else is NaN, including an unpaired surrogate.
    let mut buf = [0u8; 256];
    let mut heap = Vec::new();
    let bytes: &[u8] = if units.len() <= buf.len() {
        for (i, &u) in units.iter().enumerate() {
            if u > 0x7F {
                return f64::NAN;
            }
            buf[i] = u as u8;
        }
        &buf[..units.len()]
    } else {
        heap.reserve(units.len());
        for &u in units {
            if u > 0x7F {
                return f64::NAN;
            }
            heap.push(u as u8);
        }
        &heap
    };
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
    match bytes {
        b"Infinity" | b"+Infinity" => f64::INFINITY,
        b"-Infinity" => f64::NEG_INFINITY,
        _ => hiwave_math::parse_decimal(bytes).unwrap_or(f64::NAN),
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
