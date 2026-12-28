//! Reading and writing BigInts.
use super::{charge, div, limbs, mul, BigInt, Error, Meter, Ref, MAX_LIMBS};
use std::cmp::Ordering;

/// A radix, with the largest power of it below 2^64.
#[derive(Clone, Copy)]
struct Radix {
    radix: u64,
    /// Digits in `chunk`: `chunk == radix^digits`.
    digits: usize,
    chunk: u64,
}

impl Radix {
    /// `radix` is from 2 to 36.
    fn new(radix: u32) -> Radix {
        let radix = u64::from(radix);
        let (mut digits, mut chunk) = (1, radix);
        while let Some(next) = chunk.checked_mul(radix) {
            (digits, chunk) = (digits + 1, next);
        }
        Radix { radix, digits, chunk }
    }

    /// The bits of a digit, for a power of two.
    fn bits(self) -> Option<u32> {
        self.radix.is_power_of_two().then(|| self.radix.trailing_zeros())
    }
}

/// `StringToBigInt`: what `BigInt(text)` makes of a string and `1n == text` compares with. `None` where the text is
/// no BigInt, or one that is too big: Chrome answers both with the same `SyntaxError`, and both equal nothing.
///
/// `text` is Latin-1 bytes or UTF-16 code units.
pub fn parse<T: Copy + Into<u32>>(text: &[T], meter: &mut Meter) -> Result<Option<BigInt>, Error> {
    charge(meter, text.len())?;
    let is_space = |c: &T| is_space(code(*c));
    let Some(start) = text.iter().position(|c| !is_space(c)) else {
        return Ok(Some(BigInt::ZERO));
    };
    let end = text.iter().rposition(|c| !is_space(c)).map_or(start, |last| last + 1);
    let text = &text[start..end];
    let (radix, digits) = split_prefix(text);
    let (negative, digits) = match digits.split_first() {
        Some((&sign, rest)) if radix == 10 && code(sign) == u32::from(b'-') => (true, rest),
        Some((&sign, rest)) if radix == 10 && code(sign) == u32::from(b'+') => (false, rest),
        _ => (false, digits),
    };
    match read(negative, digits, radix, meter) {
        Err(Error::TooBig) => Ok(None),
        other => other,
    }
}

/// The value of a literal without its `n`: `0`, `12_345`, `0xFF`. The parser has checked where separators stand;
/// here they are passed over. [`Error::TooBig`] is a `SyntaxError` in Chrome. `None` if this is no literal.
pub fn parse_literal<T: Copy + Into<u32>>(text: &[T], meter: &mut Meter) -> Result<Option<BigInt>, Error> {
    charge(meter, text.len())?;
    let (radix, digits) = split_prefix(text);
    let is_separator = |c: &T| code(*c) == u32::from(b'_');
    if digits.iter().any(is_separator) {
        let digits: Vec<T> = digits.iter().copied().filter(|c| !is_separator(c)).collect();
        return read(false, &digits, radix, meter);
    }
    read(false, digits, radix, meter)
}

fn code<T: Into<u32>>(c: T) -> u32 {
    c.into()
}

fn is_space(c: u32) -> bool {
    matches!(c, 0x09..=0x0D | 0x20 | 0xA0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF)
}

fn split_prefix<T: Copy + Into<u32>>(text: &[T]) -> (u32, &[T]) {
    if let [zero, letter, digits @ ..] = text {
        if code(*zero) == u32::from(b'0') {
            match char::from_u32(code(*letter)) {
                Some('x' | 'X') => return (16, digits),
                Some('o' | 'O') => return (8, digits),
                Some('b' | 'B') => return (2, digits),
                _ => {}
            }
        }
    }
    (10, text)
}

fn digit<T: Copy + Into<u32>>(c: T, radix: u32) -> Option<u64> {
    char::from_u32(code(c)).and_then(|c| c.to_digit(radix)).map(u64::from)
}

/// The value of one digit or more. `None` if there is none, or something else among them.
fn read<T: Copy + Into<u32>>(negative: bool, text: &[T], radix: u32, meter: &mut Meter) -> Result<Option<BigInt>, Error> {
    let zeros = text.iter().position(|&c| digit(c, radix) != Some(0)).unwrap_or(text.len());
    let (zeros, text) = text.split_at(zeros);
    if zeros.is_empty() && text.is_empty() {
        return Ok(None);
    }
    let radix = Radix::new(radix);
    // The limit is on the chunks of digits and not on the value. Measured in Chrome 148, leading zeros apart: it takes
    // 268435440 hexadecimal digits, 16 to a limb, 352321515 octal ones, 21 to a limb, and 318767085 decimal ones, 19
    // to a limb, and refuses one more of each.
    let bits = radix.bits();
    let per_limb = bits.map_or(radix.digits, |bits| (64 / bits) as usize);
    if text.len().div_ceil(per_limb) > MAX_LIMBS {
        return Err(Error::TooBig);
    }
    if text.iter().any(|&c| digit(c, radix.radix as u32).is_none()) {
        return Ok(None);
    }
    let value =
        |digits: &[T]| digits.iter().fold(0, |value, &c| value * radix.radix + digit(c, radix.radix as u32).unwrap_or(0));
    // As many digits as a limb surely holds.
    if text.len() <= radix.digits {
        return Ok(Some(BigInt::from_u128(negative, u128::from(value(text)))));
    }
    let chunks = text.rchunks(per_limb).map(value);
    let limbs = match bits {
        None => combine(chunks.collect(), radix.chunk, meter)?,
        Some(bits) if 64 % bits == 0 => chunks.collect(),
        Some(bits) => pack(chunks, per_limb as u32 * bits, text.len()),
    };
    Ok(Some(BigInt::from_vec(negative, limbs)))
}

/// Joins chunks of `width` bits, the least significant first.
fn pack(chunks: impl Iterator<Item = u64>, width: u32, digits: usize) -> Vec<u64> {
    let mut out = Vec::with_capacity(digits / 21 + 1);
    let (mut held, mut bits) = (0, 0);
    for chunk in chunks {
        held |= u128::from(chunk) << bits;
        bits += width;
        if bits >= 64 {
            out.push(held as u64);
            held >>= 64;
            bits -= 64;
        }
    }
    out.push(held as u64);
    out
}

/// From this many limbs on, a number is read in two halves. Measured: as fast as one digit after the other at 512
/// limbs, a tenth faster at 1024.
const READ_SPLIT: usize = 256;

/// The value of digits to the base `chunk`, the least significant first: groups of them one digit after the other,
/// then neighbours joined, two groups to one, until one is left.
fn combine(digits: Vec<u64>, chunk: u64, meter: &mut Meter) -> Result<Vec<u64>, Error> {
    let mut groups = Vec::with_capacity(digits.len().div_ceil(READ_SPLIT));
    for group in digits.chunks(READ_SPLIT) {
        charge(meter, group.len() * group.len() / 2)?;
        groups.push(group.iter().rev().fold(Vec::with_capacity(group.len()), |mut value, &digit| {
            match limbs::mul_small(&mut value, chunk, digit) {
                0 => {}
                over => value.push(over),
            }
            value
        }));
    }
    if groups.len() > 1 {
        // `chunk^READ_SPLIT`, which is what a group counts for in the one before it.
        let mut weight = vec![1];
        for _ in 0..READ_SPLIT {
            let over = limbs::mul_small(&mut weight, chunk, 0);
            weight.push(over);
            limbs::trim_vec(&mut weight);
        }
        loop {
            let mut joined = Vec::with_capacity(groups.len().div_ceil(2));
            let mut each = groups.into_iter();
            while let Some(low) = each.next() {
                joined.push(match each.next() {
                    None => low,
                    Some(high) => {
                        // At least as long as `weight`, and so as `low`, which is below it.
                        let mut value = mul::mul(&high, &weight, meter)?;
                        limbs::add(&mut value, &low);
                        limbs::trim_vec(&mut value);
                        value
                    }
                });
            }
            groups = joined;
            if groups.len() <= 1 {
                break;
            }
            weight = mul::mul(&weight, &weight, meter)?;
            limbs::trim_vec(&mut weight);
        }
    }
    Ok(groups.pop().unwrap_or_default())
}

/// `x.toString(radix)`; [`Error::BadRadix`] for one that is not from 2 to 36.
pub fn to_string(x: Ref, radix: u32, meter: &mut Meter) -> Result<String, Error> {
    if !(2..=36).contains(&radix) {
        return Err(Error::BadRadix);
    }
    let radix = Radix::new(radix);
    if let Some(mut value) = x.small() {
        // The digits from the last one back; 64 and a sign are the most there can be.
        let mut out = [0; 65];
        let mut at = out.len();
        loop {
            at -= 1;
            // The compiler makes a product of a division by a known number.
            out[at] = character(if radix.radix == 10 { value % 10 } else { value % radix.radix });
            value = if radix.radix == 10 { value / 10 } else { value / radix.radix };
            if value == 0 {
                break;
            }
        }
        if x.negative {
            at -= 1;
            out[at] = b'-';
        }
        return Ok(ascii(out[at..].to_vec()));
    }
    let mut out = Vec::new();
    let length = checked_length(x, radix)?;
    match radix.bits() {
        Some(bits) => {
            charge(meter, length)?;
            out.reserve_exact(length);
            out.extend(x.negative.then_some(b'-'));
            write_bits(x, bits, &mut out);
        }
        None => {
            let powers = powers(x.limbs, radix.chunk, meter)?;
            out.reserve_exact(length);
            out.extend(x.negative.then_some(b'-'));
            Writer { radix, by: div::Small::new(radix.chunk), powers }.write(
                x.limbs.to_vec(),
                usize::MAX,
                0,
                &mut out,
                meter,
            )?;
        }
    }
    Ok(ascii(out))
}

fn character(digit: u64) -> u8 {
    let digit = digit as u8;
    if digit < 10 {
        b'0' + digit
    } else {
        b'a' + (digit - 10)
    }
}

fn ascii(bytes: Vec<u8>) -> String {
    // Never anything but ASCII, so the bytes are taken as they are.
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// At least as many characters as there will be, the sign included, and at most two more. Refused where Chrome 148
/// says that the string is too long.
fn checked_length(x: Ref, radix: Radix) -> Result<usize, Error> {
    let bits = x.bit_length();
    // The longest values it was seen to write, in bits; one bit more was refused. From radix 4 on the longest BigInt
    // there is can be written.
    let limit = match (radix.radix, x.negative) {
        (2, false) => 536_870_888,
        (2, true) => 536_870_886,
        (3, false) => 838_860_762,
        (3, true) => 838_860_760,
        _ => u64::MAX,
    };
    if bits > limit {
        return Err(Error::StringTooLong);
    }
    let digits = match radix.bits() {
        Some(per_digit) => bits.div_ceil(u64::from(per_digit)) as usize,
        None => (bits as f64 / (radix.radix as f64).log2()) as usize + 2,
    };
    Ok(digits + usize::from(x.negative))
}

fn write_bits(x: Ref, bits: u32, out: &mut Vec<u8>) {
    let mask = (1 << bits) - 1;
    let limb = |i: usize| x.limbs.get(i).copied().unwrap_or(0);
    let digits = x.bit_length().div_ceil(u64::from(bits));
    out.extend((0..digits).rev().map(|i| {
        let at = i * u64::from(bits);
        let low = (at / 64) as usize;
        character((limbs::wide(limb(low + 1), limb(low)) >> (at % 64)) as u64 & mask)
    }));
}

/// Up to this many limbs a number is written by dividing by one limb again and again. Measured: splitting
/// is level at 32 limbs, and takes half the time at 128.
const WRITE_SPLIT: usize = 24;

/// `chunk^1`, `chunk^2`, `chunk^4` and so on, up to half the length of `x` or a little more.
fn powers(x: &[u64], chunk: u64, meter: &mut Meter) -> Result<Vec<Vec<u64>>, Error> {
    let mut powers = Vec::new();
    if x.len() > WRITE_SPLIT {
        let mut power = vec![chunk];
        while power.len() * 2 - 1 <= x.len() {
            let mut next = mul::mul(&power, &power, meter)?;
            limbs::trim_vec(&mut next);
            powers.push(std::mem::replace(&mut power, next));
        }
        powers.push(power);
    }
    Ok(powers)
}

struct Writer {
    radix: Radix,
    by: div::Small,
    /// `radix.chunk^(2^i)`
    powers: Vec<Vec<u64>>,
}

impl Writer {
    /// Writes `x` with zeros in front to at least `width` digits, splitting it by the powers below `level`: the
    /// higher digits first, then the lower ones, so that both halves are half as long.
    fn write(&self, x: Vec<u64>, level: usize, width: usize, out: &mut Vec<u8>, meter: &mut Meter) -> Result<(), Error> {
        let x = limbs::trim(&x);
        let split =
            self.powers.iter().enumerate().take(level).rev().find(|(_, power)| limbs::cmp(x, power) != Ordering::Less);
        let Some((level, power)) = split.filter(|_| x.len() > WRITE_SPLIT) else {
            return self.write_small(x.to_vec(), width, out, meter);
        };
        let (high, low) = div::div_rem(x, power, meter)?;
        let low_width = self.radix.digits << level;
        self.write(high, level, width.saturating_sub(low_width), out, meter)?;
        self.write(low, level, low_width, out, meter)
    }

    fn write_small(&self, mut x: Vec<u64>, width: usize, out: &mut Vec<u8>, meter: &mut Meter) -> Result<(), Error> {
        charge(meter, x.len() * x.len() / 2 + width)?;
        let start = out.len();
        while !x.is_empty() {
            let mut chunk = self.by.div_rem(&mut x);
            limbs::trim_vec(&mut x);
            for _ in 0..self.radix.digits {
                if chunk == 0 && x.is_empty() {
                    break;
                }
                let radix = self.radix.radix;
                out.push(character(if radix == 10 { chunk % 10 } else { chunk % radix }));
                chunk = if radix == 10 { chunk / 10 } else { chunk / radix };
            }
        }
        let written = out.len() - start;
        out.extend(std::iter::repeat_n(b'0', width.saturating_sub(written)));
        out[start..].reverse();
        Ok(())
    }
}
