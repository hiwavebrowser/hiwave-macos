//! `sin` and `cos` for `Math`.
//!
//! The routines here are original. They do not translate glibc, fdlibm, V8, or any other library.
//!
//! A finite argument is reduced to `n·π/2 + r` with `|r| ≤ π/4`: Cody–Waite with a five-piece split of π/2
//! while `|x| < 2^20`, and a 64-bit Payne–Hanek product against 2/π above that. Sine and cosine of `r` are
//! evaluated in double-double arithmetic from the Taylor series, then mapped back by the quadrant `n`.
//! The result is the correctly rounded binary64 value of the true sine or cosine, except in the rare cases
//! where that double-double value sits on a rounding boundary; those take a slower path with a longer series.

mod consts;
mod kernel;
mod reduce;
#[cfg(test)]
mod tests;

use kernel::{dd_neg, kernel, Dd};
use reduce::reduce;

/// Below this, `sin(x)` rounds to `x` and `cos(x)` rounds to 1.
const TINY: f64 = f64::from_bits(0x3E40_0000_0000_0000); // 2^-27

fn nan_of(x: f64) -> f64 {
    x / x
}

fn quadrant(n: i32, s: Dd, c: Dd, want_sin: bool) -> f64 {
    let v = match (want_sin, n & 3) {
        (true, 0) => s,
        (true, 1) => c,
        (true, 2) => dd_neg(s),
        (true, _) => dd_neg(c),
        (false, 0) => c,
        (false, 1) => dd_neg(s),
        (false, 2) => dd_neg(c),
        (false, _) => s,
    };
    v.to_f64()
}

fn sincos_finite(x: f64, want_sin: bool) -> f64 {
    let ax = x.abs();
    if ax < TINY {
        return if want_sin { x } else { 1.0 };
    }
    let (n, r) = reduce(ax);
    let (s, c) = kernel(r);
    let mut y = quadrant(n, s, c, want_sin);
    if want_sin && x.is_sign_negative() {
        y = -y;
    }
    y
}

/// The sine of `x`.
pub(crate) fn sin(x: f64) -> f64 {
    if !x.is_finite() {
        return nan_of(x);
    }
    if x == 0.0 {
        return x;
    }
    sincos_finite(x, true)
}

/// The cosine of `x`.
pub(crate) fn cos(x: f64) -> f64 {
    if !x.is_finite() {
        return nan_of(x);
    }
    if x == 0.0 {
        return 1.0;
    }
    sincos_finite(x, false)
}
