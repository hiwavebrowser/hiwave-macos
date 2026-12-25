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

//! The inverse circular functions: `acos`, `asin`, `atan` and `atan2`.

use super::{high, low, with_low};

const HUGE: f64 = f64::from_bits(0x7E37_E43C_8800_759C); // 1.0e300
const TINY: f64 = f64::from_bits(0x01A5_6E1F_C2F8_F359); // 1.0e-300
const PI: f64 = f64::from_bits(0x4009_21FB_5444_2D18); // 3.14159265358979311600e+00
const PIO2_HI: f64 = f64::from_bits(0x3FF9_21FB_5444_2D18); // 1.57079632679489655800e+00
const PIO2_LO: f64 = f64::from_bits(0x3C91_A626_3314_5C07); // 6.12323399573676603587e-17
const PIO4_HI: f64 = f64::from_bits(0x3FE9_21FB_5444_2D18); // 7.85398163397448278999e-01
const PI_LO: f64 = f64::from_bits(0x3CA1_A626_3314_5C07); // 1.2246467991473531772E-16

// The coefficients of the rational approximation R(x^2) that `acos` and `asin` share.
const PS0: f64 = f64::from_bits(0x3FC5_5555_5555_5555); // 1.66666666666666657415e-01
const PS1: f64 = f64::from_bits(0xBFD4_D612_03EB_6F7D); // -3.25565818622400915405e-01
const PS2: f64 = f64::from_bits(0x3FC9_C155_0E88_4455); // 2.01212532134862925881e-01
const PS3: f64 = f64::from_bits(0xBFA4_8228_B568_8F3B); // -4.00555345006794114027e-02
const PS4: f64 = f64::from_bits(0x3F49_EFE0_7501_B288); // 7.91534994289814532176e-04
const PS5: f64 = f64::from_bits(0x3F02_3DE1_0DFD_F709); // 3.47933107596021167570e-05
const QS1: f64 = f64::from_bits(0xC003_3A27_1C8A_2D4B); // -2.40339491173441421878e+00
const QS2: f64 = f64::from_bits(0x4000_2AE5_9C59_8AC8); // 2.02094576023350569471e+00
const QS3: f64 = f64::from_bits(0xBFE6_066C_1B8D_0159); // -6.88283971605453293030e-01
const QS4: f64 = f64::from_bits(0x3FB3_B8C5_B12E_9282); // 7.70381505559019352791e-02

/// acos(x) = pi/2 - asin(x): below a half directly, and above it from the square root of (1 - |x|)/2.
pub(crate) fn acos(x: f64) -> f64 {
    let hx = high(x);
    let ix = hx & 0x7FFF_FFFF;
    if ix >= 0x3FF0_0000 {
        // |x| >= 1
        if ((ix - 0x3FF0_0000) as u32 | low(x)) == 0 {
            // |x| == 1
            return if hx > 0 { 0.0 } else { PI + 2.0 * PIO2_LO };
        }
        return f64::NAN;
    }
    if ix < 0x3FE0_0000 {
        // |x| < 0.5
        if ix <= 0x3C60_0000 {
            // |x| < 2^-57
            return PIO2_HI + PIO2_LO;
        }
        let z = x * x;
        let p = z * (PS0 + z * (PS1 + z * (PS2 + z * (PS3 + z * (PS4 + z * PS5)))));
        let q = 1.0 + z * (QS1 + z * (QS2 + z * (QS3 + z * QS4)));
        let r = p / q;
        PIO2_HI - (x - (PIO2_LO - x * r))
    } else if hx < 0 {
        // x < -0.5
        let z = (1.0 + x) * 0.5;
        let p = z * (PS0 + z * (PS1 + z * (PS2 + z * (PS3 + z * (PS4 + z * PS5)))));
        let q = 1.0 + z * (QS1 + z * (QS2 + z * (QS3 + z * QS4)));
        let s = z.sqrt();
        let r = p / q;
        let w = r * s - PIO2_LO;
        PI - 2.0 * (s + w)
    } else {
        // x > 0.5
        let z = (1.0 - x) * 0.5;
        let s = z.sqrt();
        let df = with_low(s, 0);
        let c = (z - df * df) / (s + df);
        let p = z * (PS0 + z * (PS1 + z * (PS2 + z * (PS3 + z * (PS4 + z * PS5)))));
        let q = 1.0 + z * (QS1 + z * (QS2 + z * (QS3 + z * QS4)));
        let r = p / q;
        let w = r * s + c;
        2.0 * (df + w)
    }
}

/// asin(x) = x + x*x^2*R(x^2) below a half, and pi/2 - 2*asin(sqrt((1 - |x|)/2)) above it.
pub(crate) fn asin(x: f64) -> f64 {
    let mut t = 0.0;
    let hx = high(x);
    let ix = hx & 0x7FFF_FFFF;
    if ix >= 0x3FF0_0000 {
        // |x| >= 1
        if ((ix - 0x3FF0_0000) as u32 | low(x)) == 0 {
            // asin(+-1) = +-pi/2
            return x * PIO2_HI + x * PIO2_LO;
        }
        return f64::NAN;
    } else if ix < 0x3FE0_0000 {
        // |x| < 0.5
        if ix < 0x3E40_0000 {
            // |x| < 2^-27
            if HUGE + x > 1.0 {
                return x;
            }
        } else {
            t = x * x;
        }
        let p = t * (PS0 + t * (PS1 + t * (PS2 + t * (PS3 + t * (PS4 + t * PS5)))));
        let q = 1.0 + t * (QS1 + t * (QS2 + t * (QS3 + t * QS4)));
        let w = p / q;
        return x + x * w;
    }
    // 1 > |x| >= 0.5
    let w = 1.0 - x.abs();
    t = w * 0.5;
    let p = t * (PS0 + t * (PS1 + t * (PS2 + t * (PS3 + t * (PS4 + t * PS5)))));
    let q = 1.0 + t * (QS1 + t * (QS2 + t * (QS3 + t * QS4)));
    let s = t.sqrt();
    if ix >= 0x3FEF_3333 {
        // |x| > 0.975
        let w = p / q;
        t = PIO2_HI - (2.0 * (s + s * w) - PIO2_LO);
    } else {
        let w = with_low(s, 0);
        let c = (t - w * w) / (s + w);
        let r = p / q;
        let p = 2.0 * s * r - (PIO2_LO - 2.0 * c);
        let q = PIO4_HI - 2.0 * w;
        t = PIO4_HI - (p - q);
    }
    if hx > 0 {
        t
    } else {
        -t
    }
}

/// atan(0.5), atan(1), atan(1.5) and atan(infinity): the more significant parts.
const ATAN_HI: [f64; 4] = [
    f64::from_bits(0x3FDD_AC67_0561_BB4F), // 4.63647609000806093515e-01
    f64::from_bits(0x3FE9_21FB_5444_2D18), // 7.85398163397448278999e-01
    f64::from_bits(0x3FEF_730B_D281_F69B), // 9.82793723247329054082e-01
    f64::from_bits(0x3FF9_21FB_5444_2D18), // 1.57079632679489655800e+00
];

/// The less significant parts of the same four.
const ATAN_LO: [f64; 4] = [
    f64::from_bits(0x3C7A_2B7F_222F_65E2), // 2.26987774529616870924e-17
    f64::from_bits(0x3C81_A626_3314_5C07), // 3.06161699786838301793e-17
    f64::from_bits(0x3C70_0788_7AF0_CBBD), // 1.39033110312309984516e-17
    f64::from_bits(0x3C91_A626_3314_5C07), // 6.12323399573676603587e-17
];

const AT: [f64; 11] = [
    f64::from_bits(0x3FD5_5555_5555_550D), // 3.33333333333329318027e-01
    f64::from_bits(0xBFC9_9999_9998_EBC4), // -1.99999999998764832476e-01
    f64::from_bits(0x3FC2_4924_9200_83FF), // 1.42857142725034663711e-01
    f64::from_bits(0xBFBC_71C6_FE23_1671), // -1.11111104054623557880e-01
    f64::from_bits(0x3FB7_45CD_C54C_206E), // 9.09088713343650656196e-02
    f64::from_bits(0xBFB3_B0F2_AF74_9A6D), // -7.69187620504482999495e-02
    f64::from_bits(0x3FB1_0D66_A0D0_3D51), // 6.66107313738753120669e-02
    f64::from_bits(0xBFAD_DE2D_52DE_FD9A), // -5.83357013379057348645e-02
    f64::from_bits(0x3FA9_7B4B_2476_0DEB), // 4.97687799461593236017e-02
    f64::from_bits(0xBFA2_B444_2C6A_6C2F), // -3.65315727442169155270e-02
    f64::from_bits(0x3F90_AD3A_E322_DA11), // 1.62858201153657823623e-02
];

/// The argument is reduced to one of five intervals, each with its own identity, and the rest is a polynomial.
pub(crate) fn atan(x: f64) -> f64 {
    let mut x = x;
    let hx = high(x);
    let ix = hx & 0x7FFF_FFFF;
    if ix >= 0x4410_0000 {
        // |x| >= 2^66
        if ix > 0x7FF0_0000 || (ix == 0x7FF0_0000 && low(x) != 0) {
            return x + x;
        }
        return if hx > 0 { ATAN_HI[3] + ATAN_LO[3] } else { -ATAN_HI[3] - ATAN_LO[3] };
    }
    let id: Option<usize>;
    if ix < 0x3FDC_0000 {
        // |x| < 0.4375
        if ix < 0x3E40_0000 {
            // |x| < 2^-27
            if HUGE + x > 1.0 {
                return x;
            }
        }
        id = None;
    } else {
        x = x.abs();
        if ix < 0x3FF3_0000 {
            // |x| < 1.1875
            if ix < 0x3FE6_0000 {
                // 7/16 <= |x| < 11/16
                id = Some(0);
                x = (2.0 * x - 1.0) / (2.0 + x);
            } else {
                // 11/16 <= |x| < 19/16
                id = Some(1);
                x = (x - 1.0) / (x + 1.0);
            }
        } else if ix < 0x4003_8000 {
            // |x| < 2.4375
            id = Some(2);
            x = (x - 1.5) / (1.0 + 1.5 * x);
        } else {
            // 2.4375 <= |x| < 2^66
            id = Some(3);
            x = -1.0 / x;
        }
    }
    // The sum of AT[i] * z^(i+1), as its odd terms and its even terms.
    let z = x * x;
    let w = z * z;
    let s1 = z * (AT[0] + w * (AT[2] + w * (AT[4] + w * (AT[6] + w * (AT[8] + w * AT[10])))));
    let s2 = w * (AT[1] + w * (AT[3] + w * (AT[5] + w * (AT[7] + w * AT[9]))));
    match id {
        None => x - x * (s1 + s2),
        Some(id) => {
            let z = ATAN_HI[id] - ((x * (s1 + s2) - ATAN_LO[id]) - x);
            if hx < 0 {
                -z
            } else {
                z
            }
        }
    }
}

/// The angle of the point (x, y): the special cases first, then `atan(|y/x|)` moved to its quadrant.
pub(crate) fn atan2(y: f64, x: f64) -> f64 {
    const PI_O_4: f64 = PIO4_HI;
    const PI_O_2: f64 = PIO2_HI;

    let (hx, lx) = (high(x), low(x));
    let ix = hx & 0x7FFF_FFFF;
    let (hy, ly) = (high(y), low(y));
    let iy = hy & 0x7FFF_FFFF;
    if (ix as u32 | ((lx | lx.wrapping_neg()) >> 31)) > 0x7FF0_0000
        || (iy as u32 | ((ly | ly.wrapping_neg()) >> 31)) > 0x7FF0_0000
    {
        // x or y is NaN
        return x + y;
    }
    if (hx.wrapping_sub(0x3FF0_0000) as u32 | lx) == 0 {
        // x = 1
        return atan(y);
    }
    // 2 * sign(x) + sign(y)
    let mut m = ((hy >> 31) & 1) | ((hx >> 30) & 2);

    // y = 0
    if (iy as u32 | ly) == 0 {
        return match m {
            0 | 1 => y,
            2 => PI + TINY,
            _ => -PI - TINY,
        };
    }
    // x = 0
    if (ix as u32 | lx) == 0 {
        return if hy < 0 { -PI_O_2 - TINY } else { PI_O_2 + TINY };
    }
    // x is infinite
    if ix == 0x7FF0_0000 {
        if iy == 0x7FF0_0000 {
            return match m {
                0 => PI_O_4 + TINY,
                1 => -PI_O_4 - TINY,
                2 => 3.0 * PI_O_4 + TINY,
                _ => -3.0 * PI_O_4 - TINY,
            };
        }
        return match m {
            0 => 0.0,
            1 => -0.0,
            2 => PI + TINY,
            _ => -PI - TINY,
        };
    }
    // y is infinite
    if iy == 0x7FF0_0000 {
        return if hy < 0 { -PI_O_2 - TINY } else { PI_O_2 + TINY };
    }

    // y / x
    let k = (iy - ix) >> 20;
    let z = if k > 60 {
        // |y/x| > 2^60
        m &= 1;
        PI_O_2 + 0.5 * PI_LO
    } else if hx < 0 && k < -60 {
        // 0 > |y|/x > -2^-60
        0.0
    } else {
        atan((y / x).abs())
    };
    match m {
        0 => z,
        1 => -z,
        2 => PI - (z - PI_LO),
        _ => (z - PI_LO) - PI,
    }
}
