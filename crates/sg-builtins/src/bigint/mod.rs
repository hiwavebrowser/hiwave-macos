//! BigInt arithmetic, with nothing of the engine in it.
//!
//! An operand is a [`Ref`]: a sign and a slice of 64-bit limbs, the least significant first, wherever they are held.
//! A result is a [`BigInt`] in ordinary memory, for the caller to copy to where it wants it; up to two limbs are held
//! in place, so arithmetic on small values allocates nothing.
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

mod limbs;
#[cfg(test)]
mod tests;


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
    /// The [`Meter`] said to stop. This is not for the program to see.
    Stopped,
}

/// Told of work about to be done, in units; answers whether to go on. A unit is some 32 products of two limbs or
/// steps along an operand, about as long as a turn of a small loop in a program.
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
    /// Any limbs will do: zeros at the end are dropped.
    pub fn new(negative: bool, limbs: &'a [u64]) -> Ref<'a> {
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

    /// The value, if its magnitude is one limb or zero.
    #[inline]
    fn small_signed(self) -> Option<i128> {
        let magnitude = i128::from(self.small()?);
        Some(if self.negative { -magnitude } else { magnitude })
    }

    fn with_sign(self, negative: bool) -> Ref<'a> {
        Ref::new(negative, self.limbs)
    }

    fn copy(self, meter: &mut Meter) -> Result<BigInt, Error> {
        charge(meter, self.limbs.len())?;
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

// Not built yet.
pub fn add(_x: Ref, _y: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn sub(_x: Ref, _y: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn mul(_x: Ref, _y: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn div(_x: Ref, _y: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn rem(_x: Ref, _y: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn pow(_x: Ref, _y: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn bit_and(_x: Ref, _y: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn bit_or(_x: Ref, _y: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn bit_xor(_x: Ref, _y: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn shl(_x: Ref, _y: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn shr(_x: Ref, _y: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn neg(_x: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn inc(_x: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn dec(_x: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn bit_not(_x: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn as_uint_n(_bits: u64, _x: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn as_int_n(_bits: u64, _x: Ref, _meter: &mut Meter) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn parse<T: Copy + Into<u32>>(_text: &[T], _meter: &mut Meter) -> Result<Option<BigInt>, Error> {
    Err(Error::Stopped)
}

pub fn parse_literal<T: Copy + Into<u32>>(_text: &[T], _meter: &mut Meter) -> Result<Option<BigInt>, Error> {
    Err(Error::Stopped)
}

pub fn to_string(_x: Ref, _radix: u32, _meter: &mut Meter) -> Result<String, Error> {
    Err(Error::Stopped)
}

pub fn from_f64(_d: f64) -> Result<BigInt, Error> {
    Err(Error::Stopped)
}

pub fn to_f64(_x: Ref) -> f64 {
    0.0
}

pub fn cmp_f64(_x: Ref, _d: f64) -> Option<Ordering> {
    None
}
