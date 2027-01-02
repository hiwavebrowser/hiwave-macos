//! `exp` and `expm1`.
//!
//! `x = k·ln2 + r` with `|r| <= ln2/2`, `ln2` in two parts, then a Taylor polynomial in `r`. The result is
//! scaled by `2^k`. No FMA.

use crate::kernel::{two_prod, two_sum};
use crate::tables::EXP_C;

/// `ln2` split so `k * LN2_HI` is exact for every integer `|k| < 2^20`.
pub(crate) const LN2_HI: f64 = f64::from_bits(0x3FE6_2E42_FEE0_0000);
pub(crate) const LN2_LO: f64 = f64::from_bits(0x3DEA_39EF_3579_3C76);
const INV_LN2: f64 = f64::from_bits(0x3FF7_1547_652B_82FE);

const OVERFLOW: f64 = 709.782_712_893_384;
const UNDERFLOW: f64 = -745.133_219_101_941_1;

fn nan_of(x: f64) -> f64 {
    x / x
}

/// Scale `y` by `2^k`, including subnormal results.
pub(crate) fn ldexp(y: f64, k: i32) -> f64 {
    if k > 1023 {
        return f64::INFINITY * y.signum();
    }
    if k >= -1022 {
        return y * f64::from_bits(((k + 1023) as u64) << 52);
    }
    if k >= -1074 {
        // subnormal: multiply by 2^(k+1074) * 2^-1074
        let n = y * f64::from_bits(((k + 1074 + 1023) as u64) << 52);
        return n * f64::from_bits(1); // 2^-1074
    }
    0.0 * y.signum()
}

/// Polynomial `exp(r)` for `|r| <= ln2/2`.
#[inline]
pub(crate) fn exp_poly(r: f64) -> f64 {
    let mut p = EXP_C[EXP_C.len() - 1];
    for &c in EXP_C.iter().rev().skip(1) {
        p = c + r * p;
    }
    1.0 + r + (r * r) * p
}

/// Reduce `x` to `k` and remainder `r`.
#[inline]
pub(crate) fn reduce_exp(x: f64) -> (i32, f64) {
    let k = (x * INV_LN2).round() as i32;
    let kf = f64::from(k);
    let (t, e) = two_prod(kf, LN2_HI);
    let (r_hi, r_lo) = two_sum(x, -t);
    let r = (r_hi - kf * LN2_LO) + (r_lo - e);
    (k, r)
}

/// The exponential of `x`.
pub fn exp(x: f64) -> f64 {
    if x.is_nan() {
        return nan_of(x);
    }
    if x == 0.0 {
        return 1.0;
    }
    if x > OVERFLOW {
        return f64::INFINITY;
    }
    if x < UNDERFLOW {
        return 0.0;
    }
    if x == f64::INFINITY {
        return x;
    }
    if x == f64::NEG_INFINITY {
        return 0.0;
    }
    let (k, r) = reduce_exp(x);
    ldexp(exp_poly(r), k)
}

/// `exp(x) - 1`, accurate near zero.
pub fn expm1(x: f64) -> f64 {
    if x.is_nan() || x == 0.0 {
        return x;
    }
    if x == f64::INFINITY {
        return x;
    }
    if x == f64::NEG_INFINITY {
        return -1.0;
    }
    if x > OVERFLOW {
        return f64::INFINITY;
    }
    if x < -37.0 {
        return -1.0;
    }
    if x.abs() < 0.5 {
        let mut p = EXP_C[EXP_C.len() - 1];
        for &c in EXP_C.iter().rev().skip(1) {
            p = c + x * p;
        }
        return x + (x * x) * p;
    }
    exp(x) - 1.0
}

/// `exp(hi + lo)` for a double-double argument, used by `pow`.
pub(crate) fn exp_dd(hi: f64, lo: f64) -> f64 {
    if hi > OVERFLOW {
        return f64::INFINITY;
    }
    if hi < UNDERFLOW {
        return 0.0;
    }
    let k = ((hi + lo) * INV_LN2).round() as i32;
    let kf = f64::from(k);
    let (t, e) = two_prod(kf, LN2_HI);
    let (r_hi, r_lo) = two_sum(hi, -t);
    let r = r_hi + ((r_lo - e) + lo - kf * LN2_LO);
    ldexp(exp_poly(r), k)
}
