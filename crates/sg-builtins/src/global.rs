//! The functions of the global object: `parseInt`, `parseFloat`, `isNaN`, `isFinite` and the URI functions.
use crate::{global, number::radix, Out};
use sg_vm::{is_space, string_to_number, Args, ErrorKind, Halt, Kind, Local, NativeFn, Scope, Store};

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let functions: [(&str, u32, NativeFn<S>); 10] = [
        ("parseFloat", 1, parse_float::<S>),
        ("parseInt", 2, parse_int::<S>),
        ("decodeURI", 1, decode_uri::<S>),
        ("decodeURIComponent", 1, decode_uri_component::<S>),
        ("encodeURI", 1, encode_uri::<S>),
        ("encodeURIComponent", 1, encode_uri_component::<S>),
        ("escape", 1, escape::<S>),
        ("unescape", 1, unescape::<S>),
        ("isFinite", 1, is_finite::<S>),
        ("isNaN", 1, is_nan::<S>),
    ];
    for (name, length, function) in functions {
        let each = outer.child();
        global(&each, name, each.function(name, length, function)?)?;
    }
    Ok(())
}

fn is_finite<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(cx.to_number(args.get(0))?.is_finite()))
}

fn is_nan<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(cx.to_number(args.get(0))?.is_nan()))
}

// ---- numbers from text ----

/// Pays for a pass over `length` units of text.
fn charge<S: Store>(cx: &Scope<'_, S>, length: usize) -> Result<(), Halt> {
    cx.charge(u32::try_from(length).unwrap_or(u32::MAX))
}

/// `units` without the white space at its start.
fn trimmed(units: &[u16]) -> &[u16] {
    let space = |unit: u16| char::from_u32(unit.into()).is_some_and(is_space);
    units.get(units.iter().take_while(|unit| space(**unit)).count()..).unwrap_or_default()
}

/// The sign `units` starts with, and what follows it.
fn sign(units: &[u16]) -> (f64, &[u16]) {
    match units.split_first() {
        Some((0x2D, rest)) => (-1.0, rest),
        Some((0x2B, rest)) => (1.0, rest),
        _ => (1.0, units),
    }
}

/// The value of a digit in `radix`, or `None`.
fn digit(unit: u16, radix: u32) -> Option<u32> {
    char::from_u32(unit.into())?.to_digit(radix)
}

fn parse_int<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (value, base) = (args.get(0), args.get(1));
    if cx.is_undefined(base) {
        // The text of a number in this range has no exponent, so what ends the digits is its point.
        match cx.kind(value) {
            Kind::Int32 => return Ok(value),
            Kind::Double => {
                let x = cx.to_number(value)?;
                if (1e-6..1e21).contains(&x.abs()) {
                    return Ok(cx.number(x.trunc()));
                }
            }
            _ => {}
        }
    }
    let text = cx.to_string(value)?;
    let base = cx.to_int32(base)?;
    let store = cx.store();
    charge(cx, store.with_string(cx.peek(text), <[u16]>::len))?;
    Ok(cx.number(store.with_string(cx.peek(text), |units| whole_number(units, base))))
}

/// The number at the start of `units` in base `base`, where 0 stands for ten or, after `0x`, sixteen.
fn whole_number(units: &[u16], base: i32) -> f64 {
    let (sign, mut rest) = sign(trimmed(units));
    let mut radix = match u32::try_from(base) {
        Ok(0) => 10,
        Ok(radix @ 2..=36) => radix,
        _ => return f64::NAN,
    };
    if base == 0 || base == 16 {
        if let [0x30, 0x58 | 0x78, after @ ..] = rest {
            (rest, radix) = (after, 16);
        }
    }
    let length = rest.iter().take_while(|unit| digit(**unit, radix).is_some()).count();
    if length == 0 {
        return f64::NAN;
    }
    let digits = rest.get(..length).unwrap_or_default();
    // Chrome drops the zeros in front before it cuts a long number into parts (`radix::from_digits`). Measured on
    // 4,965 long texts in the bases that are not exact: 1,058 read wrongly with the zeros kept, none without them.
    let zeros = digits.iter().take_while(|unit| **unit == 0x30).count();
    sign * magnitude(digits.get(zeros..).unwrap_or_default(), radix)
}

/// The number `digits`, all of them digits of `radix` and the first not zero, stand for.
fn magnitude(digits: &[u16], radix: u32) -> f64 {
    // Past the largest double in base two, and so in any.
    if digits.len() > 1024 {
        return f64::INFINITY;
    }
    let values = || digits.iter().filter_map(move |unit| digit(*unit, radix));
    // Below 2^53 every step is exact.
    let small = values().try_fold(0u64, |n, d| {
        let n = n * u64::from(radix) + u64::from(d);
        (n <= 1 << 53).then_some(n)
    });
    if let Some(n) = small {
        return n as f64;
    }
    match radix {
        10 => string_to_number(digits),
        // The language wants these rounded once, as a number in a program's text is.
        2 | 4 | 8 | 16 | 32 => {
            let mut text: Vec<u16> = "0b".encode_utf16().collect();
            for d in values() {
                text.extend((0..radix.trailing_zeros()).rev().map(|bit| 0x30 + (d >> bit & 1) as u16));
            }
            string_to_number(&text)
        }
        _ => radix::from_digits(values(), radix),
    }
}

fn parse_float<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let value = args.get(0);
    match cx.kind(value) {
        Kind::Int32 => return Ok(value),
        // A number's text reads back as the number, but for negative zero's, which is "0".
        Kind::Double => return Ok(cx.number(cx.to_number(value)? + 0.0)),
        _ => {}
    }
    let text = cx.to_string(value)?;
    let store = cx.store();
    charge(cx, store.with_string(cx.peek(text), <[u16]>::len))?;
    Ok(cx.number(store.with_string(cx.peek(text), |units| {
        let units = trimmed(units);
        units.get(..decimal_length(units)).filter(|number| !number.is_empty()).map_or(f64::NAN, string_to_number)
    })))
}

/// The length of the longest decimal number `units` starts with, 0 when there is none.
fn decimal_length(units: &[u16]) -> usize {
    let digits = |from: usize| units.iter().skip(from).take_while(|unit| matches!(unit, 0x30..=0x39)).count();
    let start = units.len() - sign(units).1.len();
    if units.iter().skip(start).copied().take(8).eq("Infinity".encode_utf16()) {
        return start + 8;
    }
    let whole = digits(start);
    let mut end = start + whole;
    if units.get(end) == Some(&0x2E) {
        let part = digits(end + 1);
        if whole + part > 0 {
            end += 1 + part;
        }
    }
    if end == start {
        return 0;
    }
    if let Some(0x45 | 0x65) = units.get(end) {
        let signed = matches!(units.get(end + 1), Some(0x2B | 0x2D));
        let first = end + 1 + usize::from(signed);
        let exponent = digits(first);
        if exponent > 0 {
            end = first + exponent;
        }
    }
    end
}

// ---- escapes ----

/// How much of a text is worked on between two looks at whether the program must stop.
const BLOCK: usize = 1 << 16;

/// The longest string there can be.
const LONGEST: usize = (1 << 29) - 24;

/// Handles the unit at an index the text has: writes what stands for it and returns the index after it, or `None`
/// for a text that is malformed.
type Step = fn(&[u16], usize, &mut Vec<u16>) -> Option<usize>;

/// `value`'s text with every unit that `stays` does not name rewritten by `step`. A text with none is returned as it
/// is.
fn rewrite<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local<'s>, stays: fn(u16) -> bool, step: Step) -> Out<'s> {
    let text = cx.to_string(value)?;
    let store = cx.store();
    let length = store.with_string(cx.peek(text), <[u16]>::len);
    let mut at = 0;
    let mut out: Option<Vec<u16>> = None;
    while at < length {
        cx.charge(BLOCK.min(length - at) as u32)?;
        let end = length.min(at + BLOCK);
        let next = store.with_string(cx.peek(text), |units| {
            while at < end {
                let run = units.get(at..end)?.iter().take_while(|unit| stays(**unit)).count();
                if out.is_none() && at + run < end {
                    out = Some(units.get(..at)?.to_vec());
                }
                if let Some(out) = &mut out {
                    out.extend(units.get(at..at + run)?);
                }
                at += run;
                if at < end {
                    at = step(units, at, out.as_mut()?)?;
                }
            }
            Some(at)
        });
        at = next.ok_or_else(|| cx.error(ErrorKind::Uri, "URI malformed"))?;
        if out.as_ref().is_some_and(|out| out.len() > LONGEST) {
            return Err(cx.range_error("Invalid string length"));
        }
    }
    match out {
        Some(out) => cx.string_units(&out),
        None => Ok(text),
    }
}

/// Letters and digits.
fn alphanumeric(unit: u16) -> bool {
    matches!(unit, 0x30..=0x39 | 0x41..=0x5A | 0x61..=0x7A)
}

/// Whether `unit` is one of the characters of `set`, which is ASCII.
fn one_of(unit: u16, set: &[u8]) -> bool {
    u8::try_from(unit).is_ok_and(|byte| set.contains(&byte))
}

/// What `encodeURIComponent` leaves alone.
fn unreserved(unit: u16) -> bool {
    alphanumeric(unit) || one_of(unit, b"-_.!~*'()")
}

/// The characters with a meaning in a whole address: `encodeURI` leaves them alone, and `decodeURI` their escapes.
fn reserved(unit: u16) -> bool {
    one_of(unit, b";/?:@&=+$,#")
}

fn plain(unit: u16) -> bool {
    unit != 0x25
}

/// `n`'s last `count` hexadecimal digits, in capitals.
fn hex(n: u32, count: u32, out: &mut Vec<u16>) {
    let digit = |i: u32| char::from_digit(n >> (4 * i) & 15, 16).map_or(0x30, |c| c.to_ascii_uppercase() as u16);
    out.extend((0..count).rev().map(digit));
}

/// One character as the bytes of its UTF-8, each `%XX`. Half a pair of surrogates is malformed.
fn encode(units: &[u16], at: usize, out: &mut Vec<u16>) -> Option<usize> {
    let c = char::decode_utf16(units.get(at..)?.iter().copied()).next()?.ok()?;
    for byte in c.encode_utf8(&mut [0; 4]).bytes() {
        out.push(0x25);
        hex(byte.into(), 2, out);
    }
    Some(at + c.len_utf16())
}

/// The number that `count` hexadecimal digits at `at` make.
fn unhex(units: &[u16], at: usize, count: usize) -> Option<u32> {
    units.get(at..at + count)?.iter().try_fold(0, |n, unit| Some(n << 4 | digit(*unit, 16)?))
}

/// The byte written `%XX` at `at`.
fn octet(units: &[u16], at: usize) -> Option<u8> {
    if units.get(at) != Some(&0x25) {
        return None;
    }
    u8::try_from(unhex(units, at + 1, 2)?).ok()
}

/// One character from the escapes of its UTF-8; those of a character that `keeps` names stay as they were written.
fn decode(units: &[u16], at: usize, out: &mut Vec<u16>, keeps: fn(u16) -> bool) -> Option<usize> {
    let first = octet(units, at)?;
    if first < 0x80 {
        if keeps(first.into()) {
            out.extend(units.get(at..at + 3)?);
        } else {
            out.push(first.into());
        }
        return Some(at + 3);
    }
    // The first byte says how many there are. The standard library refuses what is not UTF-8: a wrong count, a longer
    // form than needed, a surrogate, a character past the last.
    let mut bytes = [first, 0, 0, 0];
    let count = first.leading_ones() as usize;
    for (i, byte) in bytes.get_mut(..count)?.iter_mut().enumerate().skip(1) {
        *byte = octet(units, at + 3 * i)?;
    }
    out.extend(std::str::from_utf8(bytes.get(..count)?).ok()?.encode_utf16());
    Some(at + 3 * count)
}

fn encode_uri<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    rewrite(cx, args.get(0), |unit| unreserved(unit) || reserved(unit), encode)
}

fn encode_uri_component<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    rewrite(cx, args.get(0), unreserved, encode)
}

fn decode_uri<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    rewrite(cx, args.get(0), plain, |units, at, out| decode(units, at, out, reserved))
}

fn decode_uri_component<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    rewrite(cx, args.get(0), plain, |units, at, out| decode(units, at, out, |_| false))
}

/// `%XX`, or `%uXXXX` for a unit past 255.
fn escape<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let stays = |unit| alphanumeric(unit) || one_of(unit, b"@*_+-./");
    rewrite(cx, args.get(0), stays, |units, at, out| {
        let unit = *units.get(at)?;
        out.push(0x25);
        if unit < 256 {
            hex(unit.into(), 2, out);
        } else {
            out.push(0x75);
            hex(unit.into(), 4, out);
        }
        Some(at + 1)
    })
}

/// Undoes `escape`; a `%` that starts neither form stands for itself.
fn unescape<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    rewrite(cx, args.get(0), plain, |units, at, out| {
        let long = if units.get(at + 1) == Some(&0x75) { unhex(units, at + 2, 4) } else { None };
        let (unit, next) = match (long, unhex(units, at + 1, 2)) {
            (Some(unit), _) => (unit, at + 6),
            (None, Some(unit)) => (unit, at + 3),
            (None, None) => (0x25, at + 1),
        };
        out.push(unit as u16);
        Some(next)
    })
}
