// The following is adapted from fdlibm (http://www.netlib.org/fdlibm).
//
// ====================================================
// Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
//
// Developed at SunSoft, a Sun Microsystems, Inc. business.
// Permission to use, copy, modify, and distribute this
// software is freely granted, provided that this notice
// is preserved.
// ====================================================
//
// This file follows V8 14.8's `src/base/ieee754.cc`, fdlibm as modified by the V8 project authors.

//! `hypot`. Unlike the rest of this directory it is not from fdlibm: it follows `Math.hypot` in V8 14.8's
//! `src/builtins/math.tq`, and is kept here with the other functions that must agree with Chrome bit for bit.

/// The larger of two numbers of which neither is negative, NaN when either is.
fn larger(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a > b {
        a
    } else {
        b
    }
}

/// The square root of the sum of the squares. V8 has one way for two numbers, one for three and one for more, and
/// the three do not round alike, so each is kept.
pub(crate) fn hypot(values: &[f64]) -> f64 {
    match *values {
        [] => 0.0,
        [a] => a.abs(),
        [a, b] => {
            let (a, b) = (a.abs(), b.abs());
            if a == f64::INFINITY || b == f64::INFINITY {
                return f64::INFINITY;
            }
            let max = larger(a, b);
            if max.is_nan() {
                return f64::NAN;
            }
            if max == 0.0 {
                return 0.0;
            }
            ((a / max) * (a / max) + (b / max) * (b / max)).sqrt() * max
        }
        [a, b, c] => {
            let (a, b, c) = (a.abs(), b.abs(), c.abs());
            if a == f64::INFINITY || b == f64::INFINITY || c == f64::INFINITY {
                return f64::INFINITY;
            }
            let max = larger(larger(a, b), c);
            if max.is_nan() {
                return f64::NAN;
            }
            if max == 0.0 {
                return 0.0;
            }
            let power_a = (a / max) * (a / max);
            let power_b = (b / max) * (b / max);
            let compensation = (power_a + power_b) - power_a - power_b;
            let power_c = (c / max) * (c / max) - compensation;
            (power_a + power_b + power_c).sqrt() * max
        }
        _ => {
            let mut one_is_nan = false;
            let mut max = 0.0;
            for value in values {
                if value.is_nan() {
                    one_is_nan = true;
                } else if value.abs() > max {
                    max = value.abs();
                }
            }
            if max == f64::INFINITY {
                return f64::INFINITY;
            } else if one_is_nan {
                return f64::NAN;
            } else if max == 0.0 {
                return 0.0;
            }
            // Kahan summation of the squares, each number divided by the largest so that nothing overflows.
            let mut sum = 0.0;
            let mut compensation = 0.0;
            for value in values {
                let n = value.abs() / max;
                let summand = n * n - compensation;
                let preliminary = sum + summand;
                compensation = (preliminary - sum) - summand;
                sum = preliminary;
            }
            sum.sqrt() * max
        }
    }
}
