//! Magnitudes: slices of limbs, the least significant first.
use std::cmp::Ordering;

pub fn wide(high: u64, low: u64) -> u128 {
    u128::from(high) << 64 | u128::from(low)
}

pub fn trim(limbs: &[u64]) -> &[u64] {
    let len = limbs.iter().rposition(|&limb| limb != 0).map_or(0, |last| last + 1);
    &limbs[..len]
}

pub fn trim_vec(limbs: &mut Vec<u64>) {
    limbs.truncate(trim(limbs).len());
}

/// Of a trimmed magnitude.
pub fn bit_length(limbs: &[u64]) -> u64 {
    limbs.last().map_or(0, |last| limbs.len() as u64 * 64 - u64::from(last.leading_zeros()))
}

/// Compares two trimmed magnitudes, or any two of one length.
pub fn cmp(a: &[u64], b: &[u64]) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

/// `a += b`, where `a` is at least as long as `b`; whether there was a carry out of `a`.
pub fn add(a: &mut [u64], b: &[u64]) -> bool {
    let (low, high) = a.split_at_mut(b.len());
    let mut carry = false;
    for (x, &y) in low.iter_mut().zip(b) {
        let (sum, over) = x.overflowing_add(y);
        let (sum, again) = sum.overflowing_add(u64::from(carry));
        *x = sum;
        carry = over | again;
    }
    for x in high {
        if !carry {
            break;
        }
        (*x, carry) = x.overflowing_add(1);
    }
    carry
}

/// `a -= b`, where `a` is at least as long as `b`; whether there was a borrow out of `a`.
pub fn sub(a: &mut [u64], b: &[u64]) -> bool {
    let (low, high) = a.split_at_mut(b.len());
    let mut borrow = false;
    for (x, &y) in low.iter_mut().zip(b) {
        let (rest, under) = x.overflowing_sub(y);
        let (rest, again) = rest.overflowing_sub(u64::from(borrow));
        *x = rest;
        borrow = under | again;
    }
    for x in high {
        if !borrow {
            break;
        }
        (*x, borrow) = x.overflowing_sub(1);
    }
    borrow
}

/// `a = 2^(64 * a.len()) - a`, and 0 for 0: the two's complement.
pub fn negate(a: &mut [u64]) {
    let mut carry = true;
    for x in a {
        (*x, carry) = (!*x).overflowing_add(u64::from(carry));
    }
}

/// `a = a * y + carry`; what does not fit is returned.
pub fn mul_small(a: &mut [u64], y: u64, mut carry: u64) -> u64 {
    for x in a {
        let t = u128::from(*x) * u128::from(y) + u128::from(carry);
        *x = t as u64;
        carry = (t >> 64) as u64;
    }
    carry
}

/// `a += b * y` for slices of one length; what does not fit is returned.
#[inline]
pub fn add_mul(a: &mut [u64], b: &[u64], y: u64) -> u64 {
    let mut carry = 0;
    for (x, &z) in a.iter_mut().zip(b) {
        // At most (2^64 - 1)^2 + 2 (2^64 - 1), which is 2^128 - 1.
        let t = u128::from(z) * u128::from(y) + u128::from(*x) + u128::from(carry);
        *x = t as u64;
        carry = (t >> 64) as u64;
    }
    carry
}

/// `a -= b * y` for slices of one length; what is still to be subtracted above them is returned.
#[inline]
pub fn sub_mul(a: &mut [u64], b: &[u64], y: u64) -> u64 {
    let mut carry = 0;
    for (x, &z) in a.iter_mut().zip(b) {
        let t = u128::from(z) * u128::from(y) + u128::from(carry);
        let (rest, under) = x.overflowing_sub(t as u64);
        *x = rest;
        carry = (t >> 64) as u64 + u64::from(under);
    }
    carry
}

/// `a << shift` in one limb more than `a`, for a shift below 64.
pub fn shl(a: &[u64], shift: u32) -> Vec<u64> {
    let mut out = Vec::with_capacity(a.len() + 1);
    let mut below = 0;
    for &x in a {
        out.push((wide(x, below) << shift >> 64) as u64);
        below = x;
    }
    out.push((wide(0, below) << shift >> 64) as u64);
    out
}

/// `a >> shift`, for a shift below 64.
pub fn shr(a: &[u64], shift: u32) -> Vec<u64> {
    let above = a.iter().skip(1).chain(&[0]);
    a.iter().zip(above).map(|(&x, &above)| (wide(above, x) >> shift) as u64).collect()
}
