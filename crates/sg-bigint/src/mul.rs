//! Products of magnitudes.
use super::{charge, limbs, Error, Meter};

/// From this many limbs in the shorter operand on, a product is made of three of half the length (Karatsuba).
/// Below it the additions around the three cost more than the fourth product they save. Measured on x86-64: the two
/// ways are level at 32 limbs, and at 64 this one takes three quarters of the time.
pub const KARATSUBA: usize = 32;

/// `a * b`, as long as both together, so there may be a zero at the end.
pub fn mul(a: &[u64], b: &[u64], meter: &mut Meter) -> Result<Vec<u64>, Error> {
    let (long, short) = if a.len() < b.len() { (b, a) } else { (a, b) };
    let mut out = vec![0; long.len() + short.len()];
    if short.len() < KARATSUBA {
        schoolbook(&mut out, long, short, meter)?;
        return Ok(out);
    }
    // Pieces of the longer operand, each as long as the shorter one.
    let mut scratch = vec![0; 4 * short.len()];
    let mut product = vec![0; 2 * short.len()];
    for (i, piece) in long.chunks(short.len()).enumerate() {
        let out = &mut out[i * short.len()..];
        if piece.len() == short.len() {
            karatsuba(&mut product, piece, short, &mut scratch, meter)?;
            limbs::add(out, &product);
        } else {
            limbs::add(out, &mul(short, piece, meter)?);
        }
    }
    Ok(out)
}

/// `out = a * b`; `out` is as long as both.
fn schoolbook(out: &mut [u64], a: &[u64], b: &[u64], meter: &mut Meter) -> Result<(), Error> {
    out.fill(0);
    // Not limb by limb: small products are too quick to ask about each row.
    for (block, limbs) in b.chunks(LIMBS_AT_ONCE).enumerate() {
        charge(meter, a.len() * limbs.len())?;
        for (row, &y) in limbs.iter().enumerate() {
            let at = block * LIMBS_AT_ONCE + row;
            out[at + a.len()] = limbs::add_mul(&mut out[at..at + a.len()], a, y);
        }
    }
    Ok(())
}

const LIMBS_AT_ONCE: usize = 8;

/// `out = a * b` for `a` and `b` of one length `n`; `out` has `2n` limbs and `scratch` at least `4n`.
///
/// With `a = a1 B + a0` and `b = b1 B + b0`, the middle term `a1 b0 + a0 b1` is
/// `a0 b0 + a1 b1 - (a0 - a1)(b0 - b1)`. Taking differences keeps every factor within half the length. With `h` for
/// `n / 2` rounded up, a level needs `2h` limbs of scratch for the middle product, then `2h + 1` for the middle term
/// or whatever the next level needs; from [`KARATSUBA`] on that stays within `4n`.
fn karatsuba(out: &mut [u64], a: &[u64], b: &[u64], scratch: &mut [u64], meter: &mut Meter) -> Result<(), Error> {
    if a.len() < KARATSUBA {
        return schoolbook(out, a, b, meter);
    }
    let half = a.len().div_ceil(2);
    let (a0, a1) = a.split_at(half);
    let (b0, b1) = b.split_at(half);
    let (middle, scratch) = scratch.split_at_mut(2 * half);
    let (low, high) = out.split_at_mut(2 * half);
    let negative = {
        let (da, db) = low.split_at_mut(half);
        let (sa, sb) = (difference(da, a0, a1), difference(db, b0, b1));
        karatsuba(middle, da, db, scratch, meter)?;
        sa != sb
    };
    karatsuba(low, a0, b0, scratch, meter)?;
    karatsuba(high, a1, b1, scratch, meter)?;
    let term = &mut scratch[..2 * half + 1];
    term[..2 * half].copy_from_slice(low);
    term[2 * half] = 0;
    limbs::add(term, high);
    if negative {
        limbs::add(term, middle);
    } else {
        limbs::sub(term, middle);
    }
    limbs::add(&mut out[half..], limbs::trim(term));
    Ok(())
}

/// `out = |a - b|`, where `b` is as long as `a` or shorter; whether `a < b`.
fn difference(out: &mut [u64], a: &[u64], b: &[u64]) -> bool {
    out.copy_from_slice(a);
    let negative = limbs::sub(out, b);
    if negative {
        limbs::negate(out);
    }
    negative
}
