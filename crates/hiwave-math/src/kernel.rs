//! Single-path `f64` sine and cosine kernels on a reduced argument `(r_hi, r_lo)` with `|r_hi| <= π/4`.
//!
//! Uses only plain IEEE 754 `f64` operations (no `f64::mul_add`) so results are bit-identical across aarch64 and
//! x86_64 without software `fma()` calls.

use super::sincos_consts::{C2_HI, C2_LO, COS_TAIL, S1_HI, S1_LO, SIN_TAIL};

/// Veltkamp splitting factor `2^27 + 1` for exact `f64` product splitting without FMA.
const SPLIT: f64 = 134_217_729.0;

/// Knuth's error-free sum: `s + e == a + b` exactly.
#[inline]
pub(crate) fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let bb = s - a;
    (s, (a - (s - bb)) + (b - bb))
}

/// Dekker–Veltkamp error-free product: `p + e == a * b` exactly for normal bounded inputs (`|a|, |b| < 2^500`).
#[inline]
pub(crate) fn two_prod(a: f64, b: f64) -> (f64, f64) {
    let p = a * b;
    let ca = SPLIT * a;
    let a_hi = ca - (ca - a);
    let a_lo = a - a_hi;
    let cb = SPLIT * b;
    let b_hi = cb - (cb - b);
    let b_lo = b - b_hi;
    let e = ((a_hi * b_hi - p) + a_hi * b_lo + a_lo * b_hi) + a_lo * b_lo;
    (p, e)
}

/// Evaluates `sin(r_hi + r_lo)` for `|r_hi| <= π/4` and `|r_lo| <= 0.5 ulp(r_hi)`.
///
/// Splits the leading `-r^3 / 6` term and folds the `r^5 / 5! + ...` tail via `two_sum` so rounding stays within
/// `~0.501 ULP` across the entire reduced interval.
#[inline]
pub(crate) fn sin_kernel(r_hi: f64, r_lo: f64) -> f64 {
    let (z, z_lo) = two_prod(r_hi, r_hi);
    let p = SIN_TAIL[0]
        + z * (SIN_TAIL[1]
            + z * (SIN_TAIL[2]
                + z * (SIN_TAIL[3] + z * (SIN_TAIL[4] + z * (SIN_TAIL[5] + z * SIN_TAIL[6])))));
    let (rz_hi, rz_lo) = two_prod(r_hi, z);
    let (t1_hi, t1_lo) = two_prod(rz_hi, S1_HI);
    let (s_hi, s_lo) = two_sum(r_hi, t1_hi);
    let (u_hi, u_lo) = two_sum(s_hi, (rz_hi * z) * p);
    let rem = u_lo
        + s_lo
        + t1_lo
        + rz_hi * S1_LO
        + (rz_lo + r_hi * z_lo) * S1_HI
        + r_lo * (1.0 - 0.5 * z);
    u_hi + rem
}

/// Evaluates `cos(r_hi + r_lo)` for `|r_hi| <= π/4` and `|r_lo| <= 0.5 ulp(r_hi)`.
///
/// Splits `1 - r^2 / 2` and `r^4 / 24` via `two_sum` / `two_prod` and applies the `-r_lo * r_hi` analytical tail
/// correction, keeping rounding within `~0.501 ULP`.
#[inline]
pub(crate) fn cos_kernel(r_hi: f64, r_lo: f64) -> f64 {
    let (z, z_lo) = two_prod(r_hi, r_hi);
    let p = COS_TAIL[0]
        + z * (COS_TAIL[1]
            + z * (COS_TAIL[2]
                + z * (COS_TAIL[3] + z * (COS_TAIL[4] + z * (COS_TAIL[5] + z * COS_TAIL[6])))));
    let (w_hi, w_lo) = two_sum(1.0, -0.5 * z);
    let (zz_hi, zz_lo) = two_prod(z, z);
    let (t2_hi, t2_lo) = two_prod(zz_hi, C2_HI);
    let (u_hi, u_lo) = two_sum(w_hi, t2_hi);
    let rem = u_lo + w_lo - 0.5 * z_lo
        + t2_lo
        + zz_hi * C2_LO
        + (zz_lo + 2.0 * z * z_lo) * C2_HI
        + (zz_hi * z) * p
        - r_lo * r_hi;
    u_hi + rem
}
