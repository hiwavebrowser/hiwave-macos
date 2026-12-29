//! Natural logarithm and the derived `log1p`, `log2`, `log10`.
//!
//! `x = 2^e · m` with `m` in `[1, 2)`. A 64-piece table supplies `log(m0)` at the nearest breakpoint, and
//! `log(m/m0)` is an atanh series. `ln2` is added in two parts. No FMA.

use crate::exp::{LN2_HI, LN2_LO};
use crate::kernel::{two_prod, two_sum};
use crate::tables::LOG_TAB;

const LOG2_E: f64 = f64::from_bits(0x3FF7_1547_652B_82FE);
const LOG10_E: f64 = f64::from_bits(0x3FDB_CB7B_1526_E50E);
const TWO54: f64 = f64::from_bits(0x4350_0000_0000_0000);

fn nan_of(x: f64) -> f64 {
    x / x
}

/// `log(1+f)` for small `f`, via `s = f/(2+f)` and the atanh series.
fn log_1p_series(f: f64) -> f64 {
    let s = f / (2.0 + f);
    let s2 = s * s;
    let mut p = 1.0;
    let mut term = 1.0;
    for k in 1..12 {
        term *= s2;
        p += term / f64::from(2 * k + 1);
    }
    2.0 * s * p
}

/// Natural log as a double-double `(hi, lo)`.
pub(crate) fn log_dd(x: f64) -> (f64, f64) {
    if x == 1.0 {
        return (0.0, 0.0);
    }
    let bits = x.to_bits();
    let mut exp = ((bits >> 52) & 0x7FF) as i32;
    let mut mant_bits = bits;
    let mut scale = 0i32;
    if exp == 0 {
        let scaled = x * TWO54;
        mant_bits = scaled.to_bits();
        exp = ((mant_bits >> 52) & 0x7FF) as i32;
        scale = 54;
    }
    let e = exp - 1023 - scale;
    let m = f64::from_bits((mant_bits & ((1u64 << 52) - 1)) | (1023u64 << 52));
    let i = ((m - 1.0) * 64.0).round() as i32;
    let i = i.clamp(0, 64) as usize;
    let (tab_hi, tab_lo) = LOG_TAB[i];
    let m0 = 1.0 + (i as f64) / 64.0;
    let f = (m - m0) / m0;
    let log1f = log_1p_series(f);
    let (k_ln2, k_err) = two_prod(f64::from(e), LN2_HI);
    let (s1, e1) = two_sum(k_ln2, tab_hi);
    let rest = e1 + tab_lo + log1f + f64::from(e) * LN2_LO + k_err;
    two_sum(s1, rest)
}

/// The natural logarithm of `x`.
pub fn log(x: f64) -> f64 {
    if x.is_nan() {
        return nan_of(x);
    }
    if x == 0.0 {
        return f64::NEG_INFINITY;
    }
    if x < 0.0 {
        return f64::NAN;
    }
    if x.is_infinite() {
        return x;
    }
    if x == 1.0 {
        return 0.0;
    }
    let (hi, lo) = log_dd(x);
    hi + lo
}

/// `log(1 + x)`, accurate near zero.
pub fn log1p(x: f64) -> f64 {
    if x.is_nan() || x == 0.0 {
        return x;
    }
    if x == -1.0 {
        return f64::NEG_INFINITY;
    }
    if x < -1.0 {
        return f64::NAN;
    }
    if x.is_infinite() {
        return x;
    }
    if x.abs() < f64::from_bits(0x3E40_0000_0000_0000) {
        return x;
    }
    let u = 1.0 + x;
    if u == 1.0 {
        return x;
    }
    let l = log(u);
    // Correct the rounding of `1+x`.
    l + (x - (u - 1.0)) / u
}

fn power_of_two_log2(x: f64) -> Option<f64> {
    if !x.is_finite() || x <= 0.0 {
        return None;
    }
    let bits = x.to_bits();
    let exp = (bits >> 52) & 0x7FF;
    let frac = bits & ((1u64 << 52) - 1);
    if exp != 0 && frac == 0 {
        Some(f64::from((exp as i32) - 1023))
    } else if exp == 0 && frac != 0 && frac.is_power_of_two() {
        Some(f64::from((frac.trailing_zeros() as i32) - 1074))
    } else {
        None
    }
}

/// Base-2 logarithm.
pub fn log2(x: f64) -> f64 {
    if x.is_nan() {
        return nan_of(x);
    }
    if x == 0.0 {
        return f64::NEG_INFINITY;
    }
    if x < 0.0 {
        return f64::NAN;
    }
    if x.is_infinite() {
        return x;
    }
    if x == 1.0 {
        return 0.0;
    }
    if let Some(e) = power_of_two_log2(x) {
        return e;
    }
    let y = log(x);
    if !y.is_finite() {
        return y;
    }
    let (p, e) = two_prod(y, LOG2_E);
    p + e
}

/// Base-10 logarithm.
pub fn log10(x: f64) -> f64 {
    if x.is_nan() {
        return nan_of(x);
    }
    if x == 0.0 {
        return f64::NEG_INFINITY;
    }
    if x < 0.0 {
        return f64::NAN;
    }
    if x.is_infinite() {
        return x;
    }
    if x == 1.0 {
        return 0.0;
    }
    // Exact powers of ten in range.
    if x > 0.0 && x.is_finite() {
        let mut v = x;
        let mut k = 0i32;
        while v >= 10.0 && k < 22 {
            v /= 10.0;
            k += 1;
        }
        while v > 0.0 && v < 1.0 && k > -22 {
            v *= 10.0;
            k -= 1;
        }
        if v == 1.0 {
            return f64::from(k);
        }
    }
    let (hi, lo) = log_dd(x);
    if !hi.is_finite() {
        return hi;
    }
    let (p, e) = two_prod(hi, LOG10_E);
    p + (e + lo * LOG10_E)
}
