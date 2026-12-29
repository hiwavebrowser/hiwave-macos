//! `sin` and `cos`.
//!
//! Original HiWave implementation (no code or tables from glibc, fdlibm, V8, CORE-MATH, or RLIBM).
//!
//! A finite argument is reduced to `n·π/2 + (r_hi + r_lo)` with `|r_hi| <= π/4`: a 4-piece exact `f64`
//! Cody–Waite reduction for `|x| < 2^20`, and a sliding 4-limb Payne–Hanek reduction against 1536 bits of `2/π`
//! above that. Only the needed sine or cosine kernel is evaluated on a single deterministic `f64` path (no FMA,
//! no Ziv fallback), keeping rounding error within `~0.501 ULP` and producing identical bits on aarch64 and x86_64.

use crate::kernel::{cos_kernel, sin_kernel};
use crate::reduce::reduce;

/// Below `2^-27`, `sin(x)` rounds to `x` and `cos(x)` rounds to `1.0`.
const TINY: f64 = f64::from_bits(0x3E40_0000_0000_0000);

fn nan_of(x: f64) -> f64 {
    x / x
}

#[inline]
fn sincos_finite(x: f64, want_sin: bool) -> f64 {
    let ax = x.abs();
    if ax < TINY {
        return if want_sin { x } else { 1.0 };
    }
    let (q, r_hi, r_lo) = reduce(ax);
    let use_sin = want_sin ^ ((q & 1) != 0);
    let mut y = if use_sin {
        sin_kernel(r_hi, r_lo)
    } else {
        cos_kernel(r_hi, r_lo)
    };
    let negate = if want_sin {
        (q & 2) != 0
    } else {
        q == 1 || q == 2
    };
    if negate {
        y = -y;
    }
    if want_sin && x.is_sign_negative() {
        y = -y;
    }
    y
}

/// The sine of `x`.
pub fn sin(x: f64) -> f64 {
    if !x.is_finite() {
        return nan_of(x);
    }
    if x == 0.0 {
        return x;
    }
    sincos_finite(x, true)
}

/// The cosine of `x`.
pub fn cos(x: f64) -> f64 {
    if !x.is_finite() {
        return nan_of(x);
    }
    if x == 0.0 {
        return 1.0;
    }
    sincos_finite(x, false)
}

/// Reduced argument of a finite positive `x`, for `tan`.
#[inline]
pub(crate) fn reduce_abs(x: f64) -> (i32, f64, f64) {
    reduce(x)
}
