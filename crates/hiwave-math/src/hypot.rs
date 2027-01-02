//! Euclidean norm: scale by the largest magnitude, sum squares with a remainder, then square-root.
//!
//! The square root is the hardware correctly-rounded `sqrt`. A Newton step after that can move a
//! correctly rounded result by one ULP, so it is not applied.

use crate::kernel::two_prod;

/// `sqrt(x0² + x1² + …)`. An infinity wins over a NaN, as the language requires.
pub fn hypot(values: &[f64]) -> f64 {
    let mut max = 0.0;
    let mut saw_nan = false;
    for &v in values {
        if v.is_infinite() {
            return f64::INFINITY;
        }
        if v.is_nan() {
            saw_nan = true;
        } else {
            let a = v.abs();
            if a > max {
                max = a;
            }
        }
    }
    if saw_nan {
        return f64::NAN;
    }
    if max == 0.0 {
        return 0.0;
    }
    if values.len() == 1 {
        return max;
    }
    let mut sum = 0.0;
    let mut corr = 0.0;
    for &v in values {
        let n = v.abs() / max;
        let (sq, sq_err) = two_prod(n, n);
        let y = sq - corr;
        let t = sum + y;
        corr = (t - sum) - y;
        sum = t;
        let y2 = sq_err - corr;
        let t2 = sum + y2;
        corr = (t2 - sum) - y2;
        sum = t2;
    }
    sum.sqrt() * max
}
