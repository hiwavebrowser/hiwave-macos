//! BigInt and Number.
use super::{BigInt, Error, Ref};
use std::cmp::Ordering;

const FRACTION_BITS: u32 = 52;

/// `BigInt(d)` for a Number: exact, or refused.
pub fn from_f64(d: f64) -> Result<BigInt, Error> {
    if !d.is_finite() || d.fract() != 0.0 {
        return Err(Error::NotAnInteger);
    }
    if d.abs() < 9_007_199_254_740_992.0 {
        return Ok(BigInt::from_i128(d as i128));
    }
    let bits = d.to_bits();
    let mantissa = bits & ((1 << FRACTION_BITS) - 1) | 1 << FRACTION_BITS;
    // The value is `mantissa * 2^shift`, and from 2^53 on the shift is not negative.
    let shift = ((bits >> FRACTION_BITS & 0x7FF) as u32).saturating_sub(1023 + FRACTION_BITS);
    let wide = u128::from(mantissa) << (shift % 64);
    if shift < 64 {
        return Ok(BigInt::from_u128(d < 0.0, wide));
    }
    let mut limbs = vec![0; (shift / 64) as usize];
    limbs.extend([wide as u64, (wide >> 64) as u64]);
    Ok(BigInt::from_vec(d < 0.0, limbs))
}

/// `Number(x)`: the nearest Number, of two equally near the even one, and an infinity past the largest.
pub fn to_f64(x: Ref) -> f64 {
    let length = x.bit_length();
    if length > 1024 {
        return if x.is_negative() { f64::NEG_INFINITY } else { f64::INFINITY };
    }
    let (mut top, mut second, rest) = match x.limbs() {
        [] => return 0.0,
        [low] => (*low, 0, &[][..]),
        [rest @ .., second, top] => (*top, *second, rest),
    };
    let shift = top.leading_zeros();
    if shift > 0 {
        top = top << shift | second >> (64 - shift);
        second <<= shift;
    }
    // `top` holds the first 64 bits: 53 to keep, 11 to round by, with everything below them.
    let kept = top >> 11;
    let half = 1 << 10;
    let dropped = top & 0x7FF;
    let more = second != 0 || rest.iter().any(|&limb| limb != 0);
    let up = dropped > half || dropped == half && (more || kept & 1 == 1);
    // `kept` has the bit a Number leaves out, which adds 1 to the exponent. A carry out of the 53 bits adds
    // another, as it should, and past the largest exponent makes an infinity.
    let exponent = length + 1021;
    let magnitude = f64::from_bits((exponent << FRACTION_BITS) + kept + u64::from(up));
    if x.is_negative() {
        -magnitude
    } else {
        magnitude
    }
}

/// How `x` compares to a Number, exactly; `None` for NaN. For `<` and the others, and `==`.
pub fn cmp_f64(x: Ref, d: f64) -> Option<Ordering> {
    if d.is_nan() {
        return None;
    }
    // Past every finite Number.
    if x.bit_length() > 1024 {
        return Some(if x.is_negative() && d != f64::NEG_INFINITY || d == f64::INFINITY {
            Ordering::Less
        } else {
            Ordering::Greater
        });
    }
    match from_f64(d.trunc()) {
        // With equal whole parts the Number's fraction decides.
        Ok(whole) => Some(x.cmp(&whole.as_ref()).then_with(|| 0.0_f64.total_cmp(&(d.fract() + 0.0)))),
        Err(_) => Some(if d > 0.0 { Ordering::Less } else { Ordering::Greater }),
    }
}
