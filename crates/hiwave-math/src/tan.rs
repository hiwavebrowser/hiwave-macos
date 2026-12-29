//! `tan` on the same reducer as `sin` and `cos`.
//!
//! After reduction, `tan(n·π/2 + r) = tan(r)` or `-1/tan(r)` according to `n mod 2`. The kernels already
//! return a double-double-quality `f64`; the quotient is formed with an extra remainder so the result stays
//! within about 1 ULP.

use crate::kernel::{cos_kernel, sin_kernel, two_prod, two_sum};
use crate::sincos::reduce_abs;

const TINY: f64 = f64::from_bits(0x3E40_0000_0000_0000);

fn nan_of(x: f64) -> f64 {
    x / x
}

/// The tangent of `x`.
pub fn tan(x: f64) -> f64 {
    if !x.is_finite() {
        return nan_of(x);
    }
    if x == 0.0 {
        return x;
    }
    let ax = x.abs();
    if ax < TINY {
        return x;
    }
    let (q, r_hi, r_lo) = reduce_abs(ax);
    let s = sin_kernel(r_hi, r_lo);
    let c = cos_kernel(r_hi, r_lo);
    let y = if (q & 1) == 0 {
        div_rem(s, c)
    } else {
        -div_rem(c, s)
    };
    if x.is_sign_negative() {
        -y
    } else {
        y
    }
}

/// `a / b` with a remainder correction from the exact product of the quotient and `b`.
#[inline]
fn div_rem(a: f64, b: f64) -> f64 {
    let q = a / b;
    let (p, e) = two_prod(q, b);
    let (d, r) = two_sum(a, -p);
    q + (d + r - e) / b
}
