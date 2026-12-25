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

//! The approximated functions of `Math`. For now each one calls the platform's mathematics; the tests beside this
//! file hold Chrome's bits for them.

#[cfg(test)]
mod tests;

macro_rules! platform {
    ($($name:ident: $with:expr;)*) => {$(
        pub(crate) fn $name(x: f64) -> f64 {
            $with(x)
        }
    )*};
}

platform! {
    acos: f64::acos;
    acosh: f64::acosh;
    asin: f64::asin;
    asinh: f64::asinh;
    atan: f64::atan;
    atanh: f64::atanh;
    cbrt: f64::cbrt;
    cosh: f64::cosh;
    exp: f64::exp;
    expm1: f64::exp_m1;
    log: f64::ln;
    log10: f64::log10;
    log1p: f64::ln_1p;
    log2: f64::log2;
    sinh: f64::sinh;
    tan: f64::tan;
}

pub(crate) fn atan2(y: f64, x: f64) -> f64 {
    y.atan2(x)
}

pub(crate) fn hypot(values: &[f64]) -> f64 {
    values.iter().fold(0.0, |sum: f64, value| sum.hypot(*value))
}
