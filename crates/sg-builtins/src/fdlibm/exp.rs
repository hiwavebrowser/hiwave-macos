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

//! `exp` and `expm1`.

use super::{from_words, high, low};

const HUGE: f64 = f64::from_bits(0x7E37_E43C_8800_759C); // 1.0e+300
const O_THRESHOLD: f64 = f64::from_bits(0x4086_2E42_FEFA_39EF); // 7.09782712893383973096e+02
const LN2_HI: f64 = f64::from_bits(0x3FE6_2E42_FEE0_0000); // 6.93147180369123816490e-01
const LN2_LO: f64 = f64::from_bits(0x3DEA_39EF_3579_3C76); // 1.90821492927058770002e-10
const INVLN2: f64 = f64::from_bits(0x3FF7_1547_652B_82FE); // 1.44269504088896338700e+00

/// x = k*ln2 + r with |r| <= 0.5*ln2; exp(r) comes from a rational approximation, and the result is 2^k * exp(r).
pub(crate) fn exp(x: f64) -> f64 {
    const HALF: [f64; 2] = [0.5, -0.5];
    const U_THRESHOLD: f64 = f64::from_bits(0xC087_4910_D52D_3051); // -7.45133219101941108420e+02
    const LN2HI: [f64; 2] = [LN2_HI, -LN2_HI];
    const LN2LO: [f64; 2] = [LN2_LO, -LN2_LO];
    const P1: f64 = f64::from_bits(0x3FC5_5555_5555_553E); // 1.66666666666666019037e-01
    const P2: f64 = f64::from_bits(0xBF66_C16C_16BE_BD93); // -2.77777777770155933842e-03
    const P3: f64 = f64::from_bits(0x3F11_566A_AF25_DE2C); // 6.61375632143793436117e-05
    const P4: f64 = f64::from_bits(0xBEBB_BD41_C5D2_6BF1); // -1.65339022054652515390e-06
    const P5: f64 = f64::from_bits(0x3E66_3769_72BE_A4D0); // 4.13813679705723846039e-08
    const E: f64 = f64::from_bits(0x4005_BF0A_8B14_5769); // 2.718281828459045
    const TWOM1000: f64 = f64::from_bits(0x0170_0000_0000_0000); // 9.33263618503218878990e-302
    const TWO1023: f64 = f64::from_bits(0x7FE0_0000_0000_0000); // 8.988465674311579539e307

    let mut x = x;
    let (mut hi, mut lo) = (0.0, 0.0);
    let mut k: i32 = 0;

    let mut hx = high(x) as u32;
    // The sign bit of x.
    let xsb = ((hx >> 31) & 1) as usize;
    // The high word of |x|.
    hx &= 0x7FFF_FFFF;

    // Arguments that are not finite, or whose result is not.
    if hx >= 0x4086_2E42 {
        // |x| >= 709.78...
        if hx >= 0x7FF0_0000 {
            if ((hx & 0xF_FFFF) | low(x)) != 0 {
                return x + x;
            }
            // exp(+-infinity) = infinity, 0
            return if xsb == 0 { x } else { 0.0 };
        }
        if x > O_THRESHOLD {
            return HUGE * HUGE;
        }
        if x < U_THRESHOLD {
            return TWOM1000 * TWOM1000;
        }
    }

    // Argument reduction.
    if hx > 0x3FD6_2E42 {
        // |x| > 0.5*ln2
        if hx < 0x3FF0_A2B2 {
            // and |x| < 1.5*ln2. The reduction below would not give exactly e for x = 1.
            if x == 1.0 {
                return E;
            }
            hi = x - LN2HI[xsb];
            lo = LN2LO[xsb];
            k = 1 - xsb as i32 - xsb as i32;
        } else {
            k = (INVLN2 * x + HALF[xsb]) as i32;
            let t = f64::from(k);
            // t * LN2HI is exact here.
            hi = x - t * LN2HI[0];
            lo = t * LN2LO[0];
        }
        x = hi - lo;
    } else if hx < 0x3E30_0000 {
        // |x| < 2^-28
        if HUGE + x > 1.0 {
            return 1.0 + x;
        }
    } else {
        k = 0;
    }

    // x is now in the primary range.
    let t = x * x;
    let twopk = if k >= -1021 {
        from_words(0x3FF0_0000_i32.wrapping_add(((k as u32) << 20) as i32), 0)
    } else {
        from_words(0x3FF0_0000_u32.wrapping_add(((k + 1000) as u32) << 20) as i32, 0)
    };
    let c = x - t * (P1 + t * (P2 + t * (P3 + t * (P4 + t * P5))));
    if k == 0 {
        return 1.0 - ((x * c) / (c - 2.0) - x);
    }
    let y = 1.0 - ((lo - (x * c) / (2.0 - c)) - hi);
    if k >= -1021 {
        if k == 1024 {
            return y * 2.0 * TWO1023;
        }
        y * twopk
    } else {
        y * twopk * TWOM1000
    }
}

/// exp(x) - 1: the same reduction x = k*ln2 + r, with the rounding error of r carried along as `c`, and then
/// the result put together according to k so that nothing cancels.
pub(crate) fn expm1(x: f64) -> f64 {
    const TINY: f64 = f64::from_bits(0x01A5_6E1F_C2F8_F359); // 1.0e-300
    const Q1: f64 = f64::from_bits(0xBFA1_1111_1111_10F4); // -3.33333333333331316428e-02
    const Q2: f64 = f64::from_bits(0x3F5A_01A0_19FE_5585); // 1.58730158725481460165e-03
    const Q3: f64 = f64::from_bits(0xBF14_CE19_9EAA_DBB7); // -7.93650757867487942473e-05
    const Q4: f64 = f64::from_bits(0x3ED0_CFCA_86E6_5239); // 4.00821782732936239552e-06
    const Q5: f64 = f64::from_bits(0xBE8A_FDB7_6E09_C32D); // -2.01099218183624371326e-07
    /// 2^1023, as the decimal the C writes it with in this function.
    const TWO1023: f64 = f64::from_bits(0x7FE0_0000_0000_0000); // 8.98846567431158e+307

    let mut x = x;
    let (hi, lo);
    let mut c = 0.0;
    let k: i32;

    let mut hx = high(x) as u32;
    // The sign bit of x.
    let xsb = hx & 0x8000_0000;
    // The high word of |x|.
    hx &= 0x7FFF_FFFF;

    // Huge arguments and those that are not finite.
    if hx >= 0x4043_687A {
        // |x| >= 56*ln2
        if hx >= 0x4086_2E42 {
            // |x| >= 709.78...
            if hx >= 0x7FF0_0000 {
                if ((hx & 0xF_FFFF) | low(x)) != 0 {
                    return x + x;
                }
                // expm1(+-infinity) = infinity, -1
                return if xsb == 0 { x } else { -1.0 };
            }
            if x > O_THRESHOLD {
                return HUGE * HUGE;
            }
        }
        if xsb != 0 {
            // x < -56*ln2: -1
            if x + TINY < 0.0 {
                return TINY - 1.0;
            }
        }
    }

    // Argument reduction.
    if hx > 0x3FD6_2E42 {
        // |x| > 0.5*ln2
        if hx < 0x3FF0_A2B2 {
            // and |x| < 1.5*ln2
            if xsb == 0 {
                hi = x - LN2_HI;
                lo = LN2_LO;
                k = 1;
            } else {
                hi = x + LN2_HI;
                lo = -LN2_LO;
                k = -1;
            }
        } else {
            k = (INVLN2 * x + if xsb == 0 { 0.5 } else { -0.5 }) as i32;
            let t = f64::from(k);
            // t * LN2_HI is exact here.
            hi = x - t * LN2_HI;
            lo = t * LN2_LO;
        }
        x = hi - lo;
        c = (hi - x) - lo;
    } else if hx < 0x3C90_0000 {
        // |x| < 2^-54: x
        let t = HUGE + x;
        return x - (t - (HUGE + x));
    } else {
        k = 0;
    }

    // x is now in the primary range.
    let hfx = 0.5 * x;
    let hxs = x * hfx;
    let r1 = 1.0 + hxs * (Q1 + hxs * (Q2 + hxs * (Q3 + hxs * (Q4 + hxs * Q5))));
    let t = 3.0 - r1 * hfx;
    let mut e = hxs * ((r1 - t) / (6.0 - x * t));
    if k == 0 {
        // c is 0
        return x - (x * e - hxs);
    }
    // 2^k
    let twopk = from_words(0x3FF0_0000_i32.wrapping_add(((k as u32) << 20) as i32), 0);
    e = x * (e - c) - c;
    e -= hxs;
    if k == -1 {
        return 0.5 * (x - e) - 0.5;
    }
    if k == 1 {
        if x < -0.25 {
            return -2.0 * (e - (x + 0.5));
        }
        return 1.0 + 2.0 * (x - e);
    }
    if k <= -2 || k > 56 {
        // exp(x) - 1 is enough
        let mut y = 1.0 - (e - x);
        if k == 1024 {
            y = y * 2.0 * TWO1023;
        } else {
            y *= twopk;
        }
        return y - 1.0;
    }
    let mut y;
    if k < 20 {
        // t = 1 - 2^-k
        let t = from_words(0x3FF0_0000 - (0x20_0000 >> k), 0);
        y = t - (e - x);
        y *= twopk;
    } else {
        // t = 2^-k
        let t = from_words((0x3FF - k) << 20, 0);
        y = x - (e + t);
        y += 1.0;
        y *= twopk;
    }
    y
}
