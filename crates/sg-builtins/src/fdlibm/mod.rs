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
// The original source code covered by the above license above has been
// modified significantly by Google Inc.
// Copyright 2016 the V8 project authors. All rights reserved.
//
// This file is a Rust translation, made in 2026, of parts of V8 14.8's `src/base/ieee754.cc`. V8's licence
// (BSD-3-Clause, `LICENSE.v8`) is reproduced in THIRD_PARTY_NOTICES.md.

//! The approximated functions of `Math`, computed the way V8 computes them, so that every result has the same bits
//! as Chrome's on every platform.
//!
//! Each function keeps the constants and the order of operations of the C it follows: no step is rearranged and
//! nothing is fused. `sin`, `cos`, `tanh` and `pow` are not here: Chrome takes those from elsewhere.

mod cbrt;
mod exp;
mod hyperbolic;
mod hypot;
mod inverse;
mod log;
mod rem_pio2;
mod tan;
#[cfg(test)]
mod tests;

pub(crate) use cbrt::cbrt;
pub(crate) use exp::{exp, expm1};
pub(crate) use hyperbolic::{acosh, asinh, atanh, cosh, sinh};
pub(crate) use hypot::hypot;
pub(crate) use inverse::{acos, asin, atan, atan2};
pub(crate) use log::{log, log10, log1p, log2};
pub(crate) use tan::tan;

/// The more significant 32 bits of a double, signed as the C reads them.
fn high(x: f64) -> i32 {
    (x.to_bits() >> 32) as i32
}

/// The less significant 32 bits of a double.
fn low(x: f64) -> u32 {
    x.to_bits() as u32
}

/// A double from its two 32-bit halves.
fn from_words(high: i32, low: u32) -> f64 {
    f64::from_bits(u64::from(high as u32) << 32 | u64::from(low))
}

/// `x` with its more significant 32 bits replaced.
fn with_high(x: f64, high: i32) -> f64 {
    from_words(high, low(x))
}

/// `x` with its less significant 32 bits replaced.
fn with_low(x: f64, low: u32) -> f64 {
    from_words(high(x), low)
}
