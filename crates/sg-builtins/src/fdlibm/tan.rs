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

//! `tan`.

use super::rem_pio2::rem_pio2;
use super::{high, low, with_low};

const T: [f64; 13] = [
    f64::from_bits(0x3FD5_5555_5555_5563), // 3.33333333333334091986e-01
    f64::from_bits(0x3FC1_1111_1110_FE7A), // 1.33333333333201242699e-01
    f64::from_bits(0x3FAB_A1BA_1BB3_41FE), // 5.39682539762260521377e-02
    f64::from_bits(0x3F96_64F4_8406_D637), // 2.18694882948595424599e-02
    f64::from_bits(0x3F82_26E3_E96E_8493), // 8.86323982359930005737e-03
    f64::from_bits(0x3F6D_6D22_C956_0328), // 3.59207910759131235356e-03
    f64::from_bits(0x3F57_DBC8_FEE0_8315), // 1.45620945432529025516e-03
    f64::from_bits(0x3F43_44D8_F2F2_6501), // 5.88041240820264096874e-04
    f64::from_bits(0x3F30_26F7_1A8D_1068), // 2.46463134818469906812e-04
    f64::from_bits(0x3F14_7E88_A037_92A6), // 7.81794442939557092300e-05
    f64::from_bits(0x3F12_B80F_32F0_A7E9), // 7.14072491382608190305e-05
    f64::from_bits(0xBEF3_75CB_DB60_5373), // -1.85586374855275456654e-05
    f64::from_bits(0x3EFB_2A70_74BF_7AD4), // 2.59073051863633712884e-05
];
const PIO4: f64 = f64::from_bits(0x3FE9_21FB_5444_2D18); // 7.85398163397448278999e-01
const PIO4LO: f64 = f64::from_bits(0x3C81_A626_3314_5C07); // 3.06161699786838301793e-17

/// The tangent on [-pi/4, pi/4]: `x` with its tail `y`. With `iy` = 1 the result is tan(x + y), and with
/// `iy` = -1 it is -1/tan(x + y).
fn kernel_tan(x: f64, y: f64, iy: i32) -> f64 {
    let (mut x, mut y) = (x, y);
    let hx = high(x);
    // The high word of |x|.
    let ix = hx & 0x7FFF_FFFF;
    if ix < 0x3E30_0000 {
        // |x| < 2^-28
        if x as i32 == 0 {
            if (ix as u32 | low(x) | (iy + 1) as u32) == 0 {
                return 1.0 / x.abs();
            } else if iy == 1 {
                return x;
            } else {
                // -1 / (x + y), carefully.
                let w = x + y;
                let z = with_low(w, 0);
                let v = y - (z - x);
                let a = -1.0 / w;
                let t = with_low(a, 0);
                let s = 1.0 + t * z;
                return t + a * (s + t * v);
            }
        }
    }
    if ix >= 0x3FE5_9428 {
        // |x| >= 0.6744
        if hx < 0 {
            x = -x;
            y = -y;
        }
        let z = PIO4 - x;
        let w = PIO4LO - y;
        x = z + w;
        y = 0.0;
    }
    let z = x * x;
    let w = z * z;
    // The polynomial, as its odd terms and its even terms.
    let mut r = T[1] + w * (T[3] + w * (T[5] + w * (T[7] + w * (T[9] + w * T[11]))));
    let v = z * (T[2] + w * (T[4] + w * (T[6] + w * (T[8] + w * (T[10] + w * T[12])))));
    let s = z * x;
    r = y + z * (s * (r + v) + y);
    r += T[0] * s;
    let w = x + r;
    if ix >= 0x3FE5_9428 {
        let v = f64::from(iy);
        return f64::from(1 - ((hx >> 30) & 2)) * (v - 2.0 * (x - (w * w / (w + v) - r)));
    }
    if iy == 1 {
        w
    } else {
        // -1 / (x + r), accurately: 1/w alone would lose up to 2 ulp.
        let z = with_low(w, 0);
        // z + v = r + x
        let v = r - (z - x);
        let a = -1.0 / w;
        let t = with_low(a, 0);
        let s = 1.0 + t * z;
        t + a * (s + t * v)
    }
}

/// The argument is reduced to [-pi/4, pi/4] with a count of quarter turns, which says whether the result is the
/// tangent of what is left or minus its reciprocal.
pub(crate) fn tan(x: f64) -> f64 {
    let ix = high(x) & 0x7FFF_FFFF;
    if ix <= 0x3FE9_21FB {
        // |x| < pi/4
        kernel_tan(x, 0.0, 1)
    } else if ix >= 0x7FF0_0000 {
        // tan(infinity) and tan(NaN) are NaN.
        #[allow(clippy::eq_op)]
        let nan = x - x;
        nan
    } else {
        let (n, y) = rem_pio2(x);
        // 1 when n is even, -1 when it is odd.
        kernel_tan(y[0], y[1], 1 - ((n & 1) << 1))
    }
}
