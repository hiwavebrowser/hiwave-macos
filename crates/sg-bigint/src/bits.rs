//! The bit operators, the shifts, and `BigInt.asIntN` and `asUintN`.
use super::{charge, limbs, BigInt, Error, Meter, Ref, MAX_BITS, MAX_LIMBS};

/// `x & y`. Two negative values are too big together when the longer one has [`MAX_LIMBS`] already; so are two values
/// of different signs for `^`, unless one is zero. Measured in Chrome 148 with `t = 1n << 1073741759n`: refused are
/// `-t & -1n`, `t ^ -1n` and `-t ^ 2n`; taken are `-t & 3n`, `-t ^ 0n`, `-t ^ -1n`, `-t | 1n` and `t | -2n`.
pub fn bit_and(x: Ref, y: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    combine(x, y, |a, b| a & b, |a, b| a & b, x.negative && y.negative, meter)
}

/// `x | y`
pub fn bit_or(x: Ref, y: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    combine(x, y, |a, b| a | b, |a, b| a | b, false, meter)
}

/// `x ^ y`, with the limit of [`bit_and`].
pub fn bit_xor(x: Ref, y: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    combine(x, y, |a, b| a ^ b, |a, b| a ^ b, x.negative != y.negative, meter)
}

/// `~x`, refused only when the result does not fit.
pub fn bit_not(x: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    // -(x + 1), and zero has no sign.
    let next = super::inc(x, meter)?;
    let negative = !next.negative && !next.as_ref().is_zero();
    Ok(BigInt { negative, ..next })
}

/// `op` on the two's complements, which go on without end. `may_grow`: the magnitude of the result can be longer
/// than both operands.
#[inline(always)]
fn combine(
    x: Ref,
    y: Ref,
    op: impl Fn(u64, u64) -> u64,
    small: impl Fn(u128, u128) -> u128,
    may_grow: bool,
    meter: &mut Meter,
) -> Result<BigInt, Error> {
    let negative = op(sign_limb(x), sign_limb(y)) != 0;
    if x.limbs.len() <= 2 && y.limbs.len() <= 2 {
        // As below, on the lowest 128 bits; those above are the signs. Only -2^128 has no room.
        let value = small(low_128(128, x), low_128(128, y));
        if !negative || value != 0 {
            return Ok(BigInt::from_u128(negative, if negative { value.wrapping_neg() } else { value }));
        }
    }
    let len = x.limbs.len().max(y.limbs.len());
    if may_grow && len >= MAX_LIMBS && !x.is_zero() && !y.is_zero() {
        return Err(Error::TooBig);
    }
    charge(meter, len)?;
    let mut out: Vec<u64> = complement(x).zip(complement(y)).take(len + 1).map(|(a, b)| op(a, b)).collect();
    if negative {
        limbs::negate(&mut out);
    }
    Ok(BigInt::from_vec(negative, out))
}

fn sign_limb(x: Ref) -> u64 {
    if x.negative {
        u64::MAX
    } else {
        0
    }
}

/// The limbs of the two's complement: for `-m` those of `!m + 1`, without end.
fn complement<'a>(x: Ref<'a>) -> impl Iterator<Item = u64> + 'a {
    let flip = sign_limb(x);
    let mut carry = x.negative;
    x.limbs.iter().copied().chain(std::iter::repeat(0)).map(move |limb| {
        let (limb, over) = (limb ^ flip).overflowing_add(u64::from(carry));
        carry = over;
        limb
    })
}

/// `x << y`; a negative `y` shifts to the right.
pub fn shl(x: Ref, y: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    shift(x, y, !y.negative, meter)
}

/// `x >> y`, rounded down; a negative `y` shifts to the left.
pub fn shr(x: Ref, y: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    shift(x, y, y.negative, meter)
}

fn shift(x: Ref, y: Ref, left: bool, meter: &mut Meter) -> Result<BigInt, Error> {
    if x.is_zero() || y.is_zero() {
        return x.copy(meter);
    }
    match (left, y.small()) {
        (true, Some(by)) => shift_left(x, by, meter),
        (true, None) => Err(Error::TooBig),
        (false, by) => shift_right(x, by.unwrap_or(u64::MAX), meter),
    }
}

/// `x << by`, where `x` is not zero.
pub fn shift_left(x: Ref, by: u64, meter: &mut Meter) -> Result<BigInt, Error> {
    if by > MAX_BITS || x.bit_length() + by > MAX_BITS {
        return Err(Error::TooBig);
    }
    if let Some(magnitude) = x.two_limbs().filter(|_| x.bit_length() + by <= 128) {
        return Ok(BigInt::from_u128(x.negative, magnitude << by));
    }
    let zeros = (by / 64) as usize;
    charge(meter, zeros + x.limbs.len())?;
    let mut out = Vec::with_capacity(zeros + x.limbs.len() + 1);
    out.resize(zeros, 0);
    let shift = (by % 64) as u32;
    let mut below = 0;
    for &limb in x.limbs.iter().chain(&[0]) {
        out.push((limbs::wide(limb, below) << shift >> 64) as u64);
        below = limb;
    }
    Ok(BigInt::from_vec(x.negative, out))
}

/// `x >> by`, where neither is zero.
fn shift_right(x: Ref, by: u64, meter: &mut Meter) -> Result<BigInt, Error> {
    if by >= x.bit_length() {
        return Ok(BigInt::from_i128(-i128::from(x.negative)));
    }
    if let Some(magnitude) = x.two_limbs() {
        // As below. `by` is from 1 to 127, so there is room for the 1.
        let lost = magnitude & ((1 << by) - 1) != 0;
        return Ok(BigInt::from_u128(x.negative, (magnitude >> by) + u128::from(x.negative && lost)));
    }
    let (dropped, kept) = x.limbs.split_at((by / 64) as usize);
    charge(meter, x.limbs.len())?;
    let shift = (by % 64) as u32;
    let mut out = limbs::shr(kept, shift);
    // Rounded down, so away from zero for a negative value that loses a bit.
    let lost = dropped.iter().any(|&limb| limb != 0) || kept.first().is_some_and(|low| low & ((1 << shift) - 1) != 0);
    if x.negative && lost && limbs::add(&mut out, &[1]) {
        out.push(1);
    }
    Ok(BigInt::from_vec(x.negative, out))
}

/// `BigInt.asUintN(bits, x)`; the engine has made an index of `bits`. A negative `x` has as many bits as are asked
/// for: Chrome 148 takes 1073741760 with `-5n` and refuses 1073741761.
pub fn as_uint_n(bits: u64, x: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    if bits <= 128 {
        return Ok(BigInt::from_u128(false, low_128(bits, x)));
    }
    if !x.negative && x.bit_length() <= bits {
        return x.copy(meter);
    }
    if x.negative && bits > MAX_BITS {
        return Err(Error::TooBig);
    }
    Ok(BigInt::from_vec(false, low_bits(bits, x, meter)?))
}

/// `BigInt.asIntN(bits, x)`; the engine has made an index of `bits`.
pub fn as_int_n(bits: u64, x: Ref, meter: &mut Meter) -> Result<BigInt, Error> {
    let Some(sign_bit) = bits.checked_sub(1) else {
        return Ok(BigInt::ZERO);
    };
    if bits <= 128 {
        let value = low_128(bits, x);
        let negative = value >> sign_bit == 1;
        let magnitude = if negative { value.wrapping_neg() & (u128::MAX >> (128 - bits)) } else { value };
        return Ok(BigInt::from_u128(negative, magnitude));
    }
    if x.bit_length() < bits {
        return x.copy(meter);
    }
    // Not more than the bits of `x`, so within the limit.
    let mut out = low_bits(bits, x, meter)?;
    let negative = out.last().is_some_and(|top| top >> (sign_bit % 64) & 1 == 1);
    if negative {
        limbs::negate(&mut out);
        mask_top(&mut out, bits);
    }
    Ok(BigInt::from_vec(negative, out))
}

/// The lowest `bits` bits of the two's complement, at most 128. Only the lowest two limbs of `x` have a part in them.
fn low_128(bits: u64, x: Ref) -> u128 {
    let limb = |i: usize| x.limbs.get(i).copied().unwrap_or(0);
    let magnitude = limbs::wide(limb(1), limb(0));
    let value = if x.negative { magnitude.wrapping_neg() } else { magnitude };
    match bits {
        0 => 0,
        _ => value & (u128::MAX >> (128 - bits)),
    }
}

/// The lowest `bits` bits of the two's complement, at most [`MAX_BITS`], in as many limbs as they need.
fn low_bits(bits: u64, x: Ref, meter: &mut Meter) -> Result<Vec<u64>, Error> {
    let len = bits.div_ceil(64) as usize;
    charge(meter, len)?;
    let mut out: Vec<u64> = complement(x).take(len).collect();
    mask_top(&mut out, bits);
    Ok(out)
}

/// Clears what the last limb has above `bits` bits.
fn mask_top(limbs: &mut [u64], bits: u64) {
    if let (Some(top), 1..) = (limbs.last_mut(), bits % 64) {
        *top &= (1 << (bits % 64)) - 1;
    }
}
