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

//! `cbrt`.

use super::{from_words, high, low};

/// A first estimate from dividing the exponent by three, a polynomial that makes it good to 23 bits, and one
/// step of Newton's iteration.
pub(crate) fn cbrt(x: f64) -> f64 {
    // (1023 - 1023/3 - 0.03306235651) * 2^20
    const B1: u32 = 715_094_163;
    // (1023 - 1023/3 - 54/3 - 0.03306235651) * 2^20
    const B2: u32 = 696_219_795;

    // |1/cbrt(x) - p(x)| < 2^-23.5
    const P0: f64 = f64::from_bits(0x3FFE_03E6_0F61_E692); // 1.87595182427177009643
    const P1: f64 = f64::from_bits(0xBFFE_28E0_92F0_2420); // -1.88497979543377169875
    const P2: f64 = f64::from_bits(0x3FF9_F160_4A49_D6C2); // 1.621429720105354466140
    const P3: f64 = f64::from_bits(0xBFE8_44CB_BEE7_51D9); // -0.758397934778766047437
    const P4: f64 = f64::from_bits(0x3FC2_B000_D4E4_EDD7); // 0.145996192886612446982

    let mut hx = high(x);
    let sign = hx as u32 & 0x8000_0000;
    hx = (hx as u32 ^ sign) as i32;
    if hx >= 0x7FF0_0000 {
        // cbrt(NaN) and cbrt(infinity) are themselves.
        return x + x;
    }

    // A rough cbrt, to 5 bits.
    let mut t;
    if hx < 0x0010_0000 {
        // Zero or subnormal.
        if (hx as u32 | low(x)) == 0 {
            return x;
        }
        // 2^54
        t = from_words(0x4350_0000, 0);
        t *= x;
        let high = high(t) as u32;
        t = from_words((sign | ((high & 0x7FFF_FFFF) / 3 + B2)) as i32, 0);
    } else {
        t = from_words((sign | (hx as u32 / 3 + B1)) as i32, 0);
    }

    // A new cbrt to 23 bits: t * P(t^3 / x).
    let r = (t * t) * (t / x);
    t *= (P0 + r * (P1 + r * P2)) + ((r * r) * r) * (P3 + r * P4);

    // Round t away from zero to 23 bits, so that t * t is exact below.
    let bits = (t.to_bits().wrapping_add(0x8000_0000)) & 0xFFFF_FFFF_C000_0000;
    t = f64::from_bits(bits);

    // One step of Newton's iteration, to 53 bits.
    let s = t * t;
    let mut r = x / s;
    let w = t + t;
    r = (r - t) / (w + r);
    t + t * r
}
