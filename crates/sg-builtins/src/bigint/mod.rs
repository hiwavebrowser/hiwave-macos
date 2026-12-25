//! BigInt arithmetic, with nothing of the engine in it; only `install.rs`, the global object, knows the engine.
//!
//! An operand is a [`Ref`]: a sign and a slice of 64-bit limbs, the least significant first, wherever they are held.
//! A result is a [`BigInt`] in ordinary memory, for the caller to copy to where it wants it. Up to two limbs are held in
//! place: an operator whose operands and result have no more than that allocates nothing, and neither do [`as_int_n`]
//! and [`as_uint_n`] to 128 bits or fewer, however long the operand is.
//!
//! **Errors.** [`Error`] says what went wrong and the engine words it. The limits are Chrome 148's, measured, and
//! some are tighter than the size of the exact result: see [`add`], [`mul`] and [`bit_and`].
//!
//! **Stopping.** A program can ask for hours of work in one operation. Every function that can take long is handed a
//! [`Meter`] and tells it about work before doing it. When the meter answers `false` the function gives up with
//! [`Error::Stopped`]. Nothing but the unfinished result is lost. A step that takes time in proportion to the
//! operands (at most 128 MiB each) is announced whole and then runs to its end; products, quotients and conversions
//! are announced piece by piece.
//!
//! The recorded answers in `chrome148.txt` are written by `chrome148.mjs`, which says how to run it.

mod bits;
mod div;
mod install;
mod limbs;
mod mul;
mod number;
#[cfg(test)]
mod tests;
mod text;

pub(crate) use install::install;

pub use bits::{as_int_n, as_uint_n, bit_and, bit_not, bit_or, bit_xor, shl, shr};
pub use number::{cmp_f64, from_f64, to_f64};
pub use text::{parse, parse_literal, to_string};

use std::cmp::Ordering;

/// The most limbs a value has: Chrome 148 makes `1n << 1073741759n` and refuses `1n << 1073741760n`.
pub const MAX_LIMBS: usize = (1 << 24) - 1;
pub const MAX_BITS: u64 = MAX_LIMBS as u64 * 64;

/// Why there is no result. After each, what Chrome throws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// `RangeError: Maximum BigInt size exceeded`; for a literal, a `SyntaxError` with the same words.
    TooBig,
    /// `RangeError: Division by zero`
    DivisionByZero,
    /// `RangeError: Exponent must be positive`
    NegativeExponent,
    /// `RangeError: The number 1.5 cannot be converted to a BigInt because it is not an integer`
    NotAnInteger,
    /// `RangeError: Invalid string length`
    StringTooLong,
    /// `RangeError: toString() radix argument must be between 2 and 36`
    BadRadix,
    /// The [`Meter`] said to stop. This is not for the program to see.
    Stopped,
}

/// Told of work about to be done, in units; answers whether to go on. A unit is some 32 products of two limbs or
/// steps along an operand, about as long as a turn of a small loop in a program.
///
/// The operands are borrowed while it runs, so it must not touch the memory they are in: no allocation in the engine's
/// heap, and no collection.
pub type Meter<'a> = dyn FnMut(u32) -> bool + 'a;

const LIMBS_PER_UNIT: usize = 32;

/// Announces `limbs` steps.
fn charge(meter: &mut Meter, limbs: usize) -> Result<(), Error> {
    let units = u32::try_from(limbs / LIMBS_PER_UNIT + 1).unwrap_or(u32::MAX);
    if meter(units) {
        Ok(())
    } else {
        Err(Error::Stopped)
    }
}

/// A value held elsewhere. The last limb is never zero, and zero has no limbs and no sign.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ref<'a> {
    negative: bool,
    limbs: &'a [u64],
}

impl<'a> Ref<'a> {
    /// Zeros at the end are dropped. [`Error::TooBig`] for more than [`MAX_LIMBS`] after that, which no result has.
    pub fn new(negative: bool, limbs: &'a [u64]) -> Result<Ref<'a>, Error> {
        let value = Ref::of(negative, limbs);
        if value.limbs.len() > MAX_LIMBS {
            return Err(Error::TooBig);
        }
        Ok(value)
    }

    fn of(negative: bool, limbs: &'a [u64]) -> Ref<'a> {
        let limbs = limbs::trim(limbs);
        Ref { negative: negative && !limbs.is_empty(), limbs }
    }

    pub fn is_negative(self) -> bool {
        self.negative
    }

    pub fn is_zero(self) -> bool {
        self.limbs.is_empty()
    }

    pub fn limbs(self) -> &'a [u64] {
        self.limbs
    }

    /// The bits of the magnitude, from its highest one down.
    pub fn bit_length(self) -> u64 {
        limbs::bit_length(self.limbs)
    }

    /// What to charge a [`Meter`] for reading the value once. `==`, [`Ord`] and [`Ref::hash`] read their operands
    /// and have no meter, so a caller that holds large values does it for them.
    pub fn units(self) -> u32 {
        (self.limbs.len() / LIMBS_PER_UNIT) as u32
    }

    /// Equal values have equal hashes. Not a defence against chosen keys.
    pub fn hash(self) -> u64 {
        let mut h = 0x9E37_79B9_7F4A_7C15;
        for &limb in self.limbs {
            h = (h ^ limb).wrapping_mul(0xFF51_AFD7_ED55_8CCD);
            h ^= h >> 32;
        }
        if self.negative {
            !h
        } else {
            h
        }
    }

    /// The magnitude, if it is one limb or zero.
    #[inline]
    fn small(self) -> Option<u64> {
        match *self.limbs {
            [] => Some(0),
            [limb] => Some(limb),
            _ => None,
        }
    }

    /// The magnitude, if it is two limbs or fewer.
    #[inline]
    fn two_limbs(self) -> Option<u128> {
        match *self.limbs {
            [] => Some(0),
            [low] => Some(u128::from(low)),
            [low, high] => Some(limbs::wide(high, low)),
            _ => None,
        }
    }

    fn with_sign(self, negative: bool) -> Ref<'a> {
        Ref::of(negative, self.limbs)
    }

    fn copy(self, meter: &mut Meter) -> Result<BigInt, Error> {
        if self.limbs.len() > 2 {
            charge(meter, self.limbs.len())?;
        }
        Ok(BigInt::from_slice(self.negative, self.limbs))
    }
}

impl Ord for Ref<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.negative, other.negative) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => limbs::cmp(self.limbs, other.limbs),
            (true, true) => limbs::cmp(other.limbs, self.limbs),
        }
    }
}

impl PartialOrd for Ref<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A result.
#[derive(Clone, Debug)]
pub struct BigInt {
    negative: bool,
    store: Store,
}

/// The limbs, in the form a [`Ref`] wants them: none at the end is zero.
#[derive(Clone, Debug)]
enum Store {
    Few(u8, [u64; 2]),
    Many(Vec<u64>),
}

impl BigInt {
    pub const ZERO: BigInt = BigInt { negative: false, store: Store::Few(0, [0; 2]) };

    pub fn as_ref(&self) -> Ref<'_> {
        let limbs = match &self.store {
            Store::Few(len, limbs) => limbs.get(..usize::from(*len)).unwrap_or(limbs),
            Store::Many(limbs) => limbs,
        };
        Ref { negative: self.negative, limbs }
    }

    #[inline]
    fn from_u128(negative: bool, magnitude: u128) -> BigInt {
        let limbs = [magnitude as u64, (magnitude >> 64) as u64];
        let len = if limbs[1] != 0 { 2 } else { u8::from(limbs[0] != 0) };
        BigInt { negative: negative && len != 0, store: Store::Few(len, limbs) }
    }

    #[inline]
    fn from_i128(value: i128) -> BigInt {
        BigInt::from_u128(value < 0, value.unsigned_abs())
    }

    fn from_slice(negative: bool, limbs: &[u64]) -> BigInt {
        match *limbs::trim(limbs) {
            [] => BigInt::ZERO,
            [low] => BigInt::from_u128(negative, u128::from(low)),
            [low, high] => BigInt::from_u128(negative, limbs::wide(high, low)),
            ref limbs => BigInt { negative, store: Store::Many(limbs.to_vec()) },
        }
    }

    fn from_vec(negative: bool, mut limbs: Vec<u64>) -> BigInt {
        limbs::trim_vec(&mut limbs);
        if limbs.len() <= 2 {
            return BigInt::from_slice(negative, &limbs);
        }
        BigInt { negative, store: Store::Many(limbs) }
    }
}

impl From<u64> for BigInt {
    fn from(value: u64) -> BigInt {
        BigInt::from_u128(false, u128::from(value))
    }
}

impl From<i64> for BigInt {
    fn from(value: i64) -> BigInt {
        BigInt::from_i128(i128::from(value))
    }
}

impl PartialEq for BigInt {
    fn eq(&self, other: &BigInt) -> bool {
        self.as_ref() == other.as_ref()
    }
}

impl Eq for BigInt {}

/// `x + y`. Two values of one sign are too big together when the longer one has [`MAX_LIMBS`] already, whether or not
/// there is a carry; only zero can be added to it. Measured in Chrome 148 with `t = 1n << 1073741759n`: refused are
/// `t + 1n`, `t - -1n`, `-t - 1n` and `(t >> 63n) + 1n`; taken are `t + 0n`, `0n - t`, `t - 1n` and `(t >> 64n) + 1n`.
pub fn add(x: Ref, y: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    sum(x, y, false, meter)
}

/// `x - y`, with the limit of [`add`].
pub fn sub(x: Ref, y: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    sum(x, y.with_sign(!y.negative), false, meter)
}

/// `x++`. Unlike `x + 1n` this is refused only when the result itself does not fit. Measured in Chrome 148 with `++`
/// and `--` on the shortest and the longest value of [`MAX_LIMBS`].
pub fn inc(x: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    sum(x, Ref::of(false, &[1]), true, meter)
}

/// `x--`, with the limit of [`inc`].
pub fn dec(x: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    sum(x, Ref::of(true, &[1]), true, meter)
}

/// `-x`
pub fn neg(x: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    x.with_sign(!x.negative).copy(meter)
}

/// `exact`: the limit is on the result, and not on the operands' length.
fn sum(x: Ref, y: Ref, exact: bool, meter: &mut Meter) -> Result<BigInt, Error> {
    if let (Some(a), Some(b)) = (x.two_limbs(), y.two_limbs()) {
        // As below, except that a carry out of two limbs is left to it.
        match (x.negative == y.negative, a.checked_sub(b)) {
            (true, _) => {
                if let Some(sum) = a.checked_add(b) {
                    return Ok(BigInt::from_u128(x.negative, sum));
                }
            }
            (false, Some(rest)) => return Ok(BigInt::from_u128(x.negative, rest)),
            (false, None) => return Ok(BigInt::from_u128(y.negative, b - a)),
        }
    }
    if y.is_zero() {
        return x.copy(meter);
    }
    if x.is_zero() {
        return y.copy(meter);
    }
    let len = x.limbs.len().max(y.limbs.len());
    charge(meter, len)?;
    let (long, short) = if limbs::cmp(x.limbs, y.limbs).is_lt() { (y, x) } else { (x, y) };
    if x.negative != y.negative {
        let mut out = long.limbs.to_vec();
        limbs::sub(&mut out, short.limbs);
        return Ok(BigInt::from_vec(long.negative, out));
    }
    if !exact && len >= MAX_LIMBS {
        return Err(Error::TooBig);
    }
    let mut out = Vec::with_capacity(len + 1);
    out.extend_from_slice(long.limbs);
    if limbs::add(&mut out, short.limbs) {
        if len >= MAX_LIMBS {
            return Err(Error::TooBig);
        }
        out.push(1);
    }
    Ok(BigInt::from_vec(x.negative, out))
}

/// `x * y`. The product is too big when the operands have more than [`MAX_LIMBS`] together, even where it would fit.
/// Measured in Chrome 148 with `t = 1n << 1073741759n`: refused are `t * 1n`, `(t >> 63n) * 1n` and
/// `(t >> 64n) * (1n << 64n)`; taken are `t * 0n`, `(t >> 64n) * 2n` and `(t >> 64n) * (1n << 63n)`.
pub fn mul(x: Ref, y: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    let negative = x.negative != y.negative;
    if let (Some(a), Some(b)) = (x.small(), y.small()) {
        return Ok(BigInt::from_u128(negative, u128::from(a) * u128::from(b)));
    }
    if let Some(product) = x.two_limbs().zip(y.two_limbs()).and_then(|(a, b)| a.checked_mul(b)) {
        return Ok(BigInt::from_u128(negative, product));
    }
    if x.is_zero() || y.is_zero() {
        return Ok(BigInt::ZERO);
    }
    if x.limbs.len() + y.limbs.len() > MAX_LIMBS {
        return Err(Error::TooBig);
    }
    Ok(BigInt::from_vec(negative, mul::mul(x.limbs, y.limbs, meter)?))
}

/// `x / y`, rounded towards zero.
pub fn div(x: Ref, y: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    let negative = x.negative != y.negative;
    if let (Some(a), Some(b)) = (x.small(), y.small()) {
        let quotient = a.checked_div(b).ok_or(Error::DivisionByZero)?;
        return Ok(BigInt::from_u128(negative, u128::from(quotient)));
    }
    if let (Some(a), Some(b)) = (x.two_limbs(), y.two_limbs()) {
        return Ok(BigInt::from_u128(negative, a.checked_div(b).ok_or(Error::DivisionByZero)?));
    }
    if y.is_zero() {
        return Err(Error::DivisionByZero);
    }
    // What the comparison reads at most.
    charge(meter, x.limbs.len().min(y.limbs.len()))?;
    if limbs::cmp(x.limbs, y.limbs).is_lt() {
        return Ok(BigInt::ZERO);
    }
    Ok(BigInt::from_vec(negative, div::div_rem(x.limbs, y.limbs, meter)?.0))
}

/// `x % y`; the sign is that of `x`.
pub fn rem(x: Ref, y: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    if let (Some(a), Some(b)) = (x.small(), y.small()) {
        let rest = a.checked_rem(b).ok_or(Error::DivisionByZero)?;
        return Ok(BigInt::from_u128(x.negative, u128::from(rest)));
    }
    if let (Some(a), Some(b)) = (x.two_limbs(), y.two_limbs()) {
        return Ok(BigInt::from_u128(x.negative, a.checked_rem(b).ok_or(Error::DivisionByZero)?));
    }
    if y.is_zero() {
        return Err(Error::DivisionByZero);
    }
    // What the comparison reads at most.
    charge(meter, x.limbs.len().min(y.limbs.len()))?;
    if limbs::cmp(x.limbs, y.limbs).is_lt() {
        return x.copy(meter);
    }
    Ok(BigInt::from_vec(x.negative, div::div_rem(x.limbs, y.limbs, meter)?.1))
}

/// `x ** y`, by squaring and multiplying from the lowest bit of `y` up: Knuth, "The art of computer programming",
/// volume 2, 4.6.3, algorithm A.
///
/// The products on the way have the limit of [`mul`], which matters only for results of exactly [`MAX_LIMBS`]: some of
/// those are refused though they would fit. Measured in Chrome 148 on both sides of where that starts, with the same
/// answers as here: taken are `3n ** 677455588n`, `5n ** 462435386n`, `7n ** 382474531n`, `10n ** 323228463n`,
/// `11n ** 310380973n` and `(2n ** 64n - 1n) ** 16777215n`; refused are the first five with 1 more in the exponent,
/// `4n ** 536870879n`, `16n ** 268435439n`, `(2n ** 63n) ** 17043519n`, `(2n ** 64n) ** 16777214n` and
/// `(2n ** 64n + 1n) ** 16777214n`. `2n` and `-2n` are taken to every power that fits, `1073741759n` the last.
pub fn pow(x: Ref, y: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    if y.negative {
        return Err(Error::NegativeExponent);
    }
    let odd = y.limbs.first().is_some_and(|low| low & 1 == 1);
    if y.is_zero() || x.limbs == [1] {
        return Ok(BigInt::from_u128(x.negative && odd, 1));
    }
    if x.is_zero() {
        return Ok(BigInt::ZERO);
    }
    if y.limbs == [1] {
        return x.copy(meter);
    }
    // |x| is 2 or more, so the result has more than `y` bits, and at least `y` times one less than those of `x`.
    let mut n = y.small().filter(|&n| n < MAX_BITS).ok_or(Error::TooBig)?;
    if n.saturating_mul(x.bit_length() - 1) >= MAX_BITS {
        return Err(Error::TooBig);
    }
    if x.limbs == [2] {
        return bits::shift_left(Ref::of(x.negative && odd, &[1]), n, meter);
    }
    let mut result = BigInt::from(1_u64);
    let mut square = x.copy(meter)?;
    loop {
        if n % 2 == 1 {
            result = mul(result.as_ref(), square.as_ref(), meter)?;
        }
        n /= 2;
        if n == 0 {
            return Ok(result);
        }
        square = mul(square.as_ref(), square.as_ref(), meter)?;
    }
}
