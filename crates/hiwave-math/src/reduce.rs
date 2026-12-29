//! Argument reduction: `|x| = n·π/2 + (r_hi + r_lo)` with `|r_hi| <= π/4`, returning `(n mod 4, r_hi, r_lo)`.

use super::kernel::{two_prod, two_sum};
use super::sincos_consts::{
    PIO2_0, PIO2_1, PIO2_2, PIO2_3, PIO2_HI, PIO2_LO, PIO4, TWO_OVER_PI, TWO_OVER_PI_F64,
};

/// Below `2^20` we use a 4-piece exact `f64` Cody–Waite reduction; at or above `2^20` we use a sliding 4-limb
/// Payne–Hanek reduction.
const MEDIUM_LIMIT: f64 = 1_048_576.0;

/// Reduce a finite positive `x`. Returns `(n mod 4, r_hi, r_lo)`.
#[inline]
pub(crate) fn reduce(x: f64) -> (i32, f64, f64) {
    if x <= PIO4 {
        return (0, x, 0.0);
    }
    if x < MEDIUM_LIMIT {
        cody_waite(x)
    } else {
        payne_hanek(x)
    }
}

/// 4-piece `f64` Cody–Waite reduction for `π/4 < x < 2^20`.
///
/// Each of `PIO2_0`, `PIO2_1`, `PIO2_2` has at least 21 trailing zero mantissa bits, so multiplying by any integer
/// `fn_ < 2^20` is exact in `f64`, and `x - fn_ * PIO2_0` is exact by Sterbenz's Lemma.
#[inline]
fn cody_waite(x: f64) -> (i32, f64, f64) {
    let n = (x * TWO_OVER_PI_F64 + 0.5) as i64;
    let fn_ = n as f64;
    let t0 = x - fn_ * PIO2_0;
    let (t1, e1) = two_sum(t0, -(fn_ * PIO2_1));
    let (t2, e2) = two_sum(t1, -(fn_ * PIO2_2));
    let tail = (e1 + e2) - fn_ * PIO2_3;
    let (r_hi, r_lo) = two_sum(t2, tail);
    ((n as i32) & 3, r_hi, r_lo)
}

/// Extracts 64 bits `[pos .. pos + 64)` from a 5-limb little-endian integer. `pos` may be `-1` when the binary
/// point sits at bit 191, shifting in a single zero bit at the LSB.
#[inline]
fn slice64(limbs: &[u64; 5], pos: i32) -> u64 {
    if pos < 0 {
        return limbs[0] << ((-pos) as u32);
    }
    let idx = (pos as usize) / 64;
    let off = (pos as u32) % 64;
    let lo = if idx < 5 { limbs[idx] } else { 0 };
    if off == 0 {
        lo
    } else {
        let hi = if idx + 1 < 5 { limbs[idx + 1] } else { 0 };
        (lo >> off) | (hi << (64 - off))
    }
}

/// Sliding 4-limb Payne–Hanek reduction for `x >= 2^20`.
///
/// Multiplies the 53-bit significand by the 4 consecutive `u64` limbs of `2/π` starting at bit offset `e - 52`
/// (giving at least 191 fractional bits — over 128 bits of precision left even after Kahan's worst-case 61-bit
/// cancellation), normalizes the 192-bit fractional magnitude, and scales by `π/2`.
#[cold]
#[inline(never)]
fn payne_hanek(x: f64) -> (i32, f64, f64) {
    let bits = x.to_bits();
    let e = (((bits >> 52) & 0x7FF) as i32) - 1023;
    let mant = (bits & ((1u64 << 52) - 1)) | (1u64 << 52);

    // x = mant * 2^p with p = e - 52 >= -32. Bits of 2/π at index <= p - 3 only contribute multiples of 4.
    let p = e - 52;
    let limb_start = if p > 2 { ((p - 2) / 64) as usize } else { 0 };
    let bit_shift = p - (limb_start as i32) * 64; // in [-32..=65]

    let m = mant as u128;
    let p3 = m * (TWO_OVER_PI[limb_start + 3] as u128);
    let p2 = m * (TWO_OVER_PI[limb_start + 2] as u128) + (p3 >> 64);
    let p1 = m * (TWO_OVER_PI[limb_start + 1] as u128) + (p2 >> 64);
    let p0 = m * (TWO_OVER_PI[limb_start] as u128) + (p1 >> 64);
    let limbs: [u64; 5] = [
        p3 as u64,
        p2 as u64,
        p1 as u64,
        p0 as u64,
        (p0 >> 64) as u64,
    ];

    // Binary point of `x * 2/π` sits at bit `bp = 256 - bit_shift` (in [191..=288]).
    let bp = 256 - bit_shift;
    let mut q = (slice64(&limbs, bp) & 3) as i32;
    let mut f2 = slice64(&limbs, bp - 64);
    let mut f1 = slice64(&limbs, bp - 128);
    let mut f0 = slice64(&limbs, bp - 192);

    let round_up = (f2 >> 63) != 0;
    if round_up {
        q = (q + 1) & 3;
        let (n0, c0) = (!f0).overflowing_add(1);
        let (n1, c1) = (!f1).overflowing_add(u64::from(c0));
        let n2 = (!f2).wrapping_add(u64::from(c1));
        (f2, f1, f0) = (n2, n1, n0);
    }

    // Normalize the 192-bit fractional magnitude into the top bits of a u128 so `value == top * 2^exp_shift`.
    let (top, exp_shift): (u128, i32) = if f2 != 0 {
        let lz = f2.leading_zeros();
        let hi = if lz == 0 {
            f2
        } else {
            (f2 << lz) | (f1 >> (64 - lz))
        };
        let lo = if lz == 0 {
            f1
        } else {
            (f1 << lz) | (f0 >> (64 - lz))
        };
        (((hi as u128) << 64) | (lo as u128), -(lz as i32) - 128)
    } else if f1 != 0 {
        let lz = f1.leading_zeros();
        let hi = if lz == 0 {
            f1
        } else {
            (f1 << lz) | (f0 >> (64 - lz))
        };
        let lo = if lz == 0 { f0 } else { f0 << lz };
        (((hi as u128) << 64) | (lo as u128), -(lz as i32) - 192)
    } else if f0 != 0 {
        let lz = f0.leading_zeros();
        (((f0 << lz) as u128) << 64, -(lz as i32) - 256)
    } else {
        return (q, 0.0, 0.0);
    };

    // Split top 106 bits of `top` into two exact 53-bit `f64` values and scale by powers of two.
    let hi53 = (top >> 75) as u64;
    let lo53 = ((top >> 22) & ((1u128 << 53) - 1)) as u64;
    let scale_hi = f64::from_bits(((1023 + exp_shift + 75) as u64) << 52);
    let scale_lo = f64::from_bits(((1023 + exp_shift + 22) as u64) << 52);
    let (f_hi, f_lo) = two_sum((hi53 as f64) * scale_hi, (lo53 as f64) * scale_lo);

    // Multiply `(f_hi + f_lo)` by `π/2 = PIO2_HI + PIO2_LO`.
    let (pr_hi, pr_e) = two_prod(f_hi, PIO2_HI);
    let pr_lo = pr_e + f_hi * PIO2_LO + f_lo * PIO2_HI;
    let (r_hi, r_lo) = two_sum(pr_hi, pr_lo);

    if round_up {
        (q, -r_hi, -r_lo)
    } else {
        (q, r_hi, r_lo)
    }
}
