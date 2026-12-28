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

//! The logarithms: `log`, `log1p`, `log2` and `log10`.

use super::{from_words, high, low, with_high, with_low};

const LN2_HI: f64 = f64::from_bits(0x3FE6_2E42_FEE0_0000); // 6.93147180369123816490e-01
const LN2_LO: f64 = f64::from_bits(0x3DEA_39EF_3579_3C76); // 1.90821492927058770002e-10
const TWO54: f64 = f64::from_bits(0x4350_0000_0000_0000); // 1.80143985094819840000e+16
const LG1: f64 = f64::from_bits(0x3FE5_5555_5555_5593); // 6.666666666666735130e-01
const LG2: f64 = f64::from_bits(0x3FD9_9999_9997_FA04); // 3.999999999940941908e-01
const LG3: f64 = f64::from_bits(0x3FD2_4924_9422_9359); // 2.857142874366239149e-01
const LG4: f64 = f64::from_bits(0x3FCC_71C5_1D8E_78AF); // 2.222219843214978396e-01
const LG5: f64 = f64::from_bits(0x3FC7_4664_96CB_03DE); // 1.818357216161805012e-01
const LG6: f64 = f64::from_bits(0x3FC3_9A09_D078_C69F); // 1.531383769920937332e-01
const LG7: f64 = f64::from_bits(0x3FC2_F112_DF3E_5244); // 1.479819860511658591e-01

/// x = 2^k * (1 + f) with sqrt(2)/2 < 1 + f < sqrt(2); log(1 + f) comes from a polynomial in s = f/(2 + f), and
/// the result is k*ln2 + log(1 + f), with ln2 in two parts.
pub(crate) fn log(x: f64) -> f64 {
    const ONE_THIRD: f64 = f64::from_bits(0x3FD5_5555_5555_5555); // 0.33333333333333333

    let mut x = x;
    let (mut hx, lx) = (high(x), low(x));

    let mut k: i32 = 0;
    if hx < 0x0010_0000 {
        // x < 2^-1022
        if ((hx & 0x7FFF_FFFF) as u32 | lx) == 0 {
            // log(+-0) = -infinity
            return f64::NEG_INFINITY;
        }
        if hx < 0 {
            // log of a negative number
            return f64::NAN;
        }
        // A subnormal number: scale x up.
        k -= 54;
        x *= TWO54;
        hx = high(x);
    }
    if hx >= 0x7FF0_0000 {
        return x + x;
    }
    k += (hx >> 20) - 1023;
    hx &= 0x000F_FFFF;
    let mut i = (hx + 0x9_5F64) & 0x10_0000;
    // Normalize x or x/2.
    x = with_high(x, hx | (i ^ 0x3FF0_0000));
    k += i >> 20;
    let f = x - 1.0;
    if (0x000F_FFFF & (2 + hx)) < 3 {
        // -2^-20 <= f < 2^-20
        if f == 0.0 {
            if k == 0 {
                return 0.0;
            }
            let dk = f64::from(k);
            return dk * LN2_HI + dk * LN2_LO;
        }
        let r = f * f * (0.5 - ONE_THIRD * f);
        if k == 0 {
            return f - r;
        }
        let dk = f64::from(k);
        return dk * LN2_HI - ((r - dk * LN2_LO) - f);
    }
    let s = f / (2.0 + f);
    let dk = f64::from(k);
    let z = s * s;
    i = hx - 0x6_147A;
    let w = z * z;
    let j = 0x6_B851 - hx;
    let t1 = w * (LG2 + w * (LG4 + w * LG6));
    let t2 = z * (LG1 + w * (LG3 + w * (LG5 + w * LG7)));
    i |= j;
    let r = t2 + t1;
    if i > 0 {
        let hfsq = 0.5 * f * f;
        if k == 0 {
            f - (hfsq - s * (hfsq + r))
        } else {
            dk * LN2_HI - ((hfsq - (s * (hfsq + r) + dk * LN2_LO)) - f)
        }
    } else if k == 0 {
        f - s * (f - r)
    } else {
        dk * LN2_HI - ((s * (f - r) - dk * LN2_LO) - f)
    }
}

/// log(1 + x): 1 + x = 2^k * (1 + f) as in `log`, with a correction term `c` for what rounding 1 + x lost.
pub(crate) fn log1p(x: f64) -> f64 {
    const TWO_THIRDS: f64 = f64::from_bits(0x3FE5_5555_5555_5555); // 0.66666666666666666

    let (mut f, mut c) = (0.0, 0.0);
    let mut hu: i32 = 0;

    let hx = high(x);
    let ax = hx & 0x7FFF_FFFF;

    let mut k: i32 = 1;
    if hx < 0x3FDA_827A {
        // 1 + x < sqrt(2)
        if ax >= 0x3FF0_0000 {
            // x <= -1
            return if x == -1.0 { f64::NEG_INFINITY } else { f64::NAN };
        }
        if ax < 0x3E20_0000 {
            // |x| < 2^-29
            return if TWO54 + x > 0.0 && ax < 0x3C90_0000 {
                // |x| < 2^-54
                x
            } else {
                x - x * x * 0.5
            };
        }
        if hx > 0 || hx <= 0xBFD2_BEC4_u32 as i32 {
            // sqrt(2)/2 <= 1 + x < sqrt(2)
            k = 0;
            f = x;
            hu = 1;
        }
    }
    if hx >= 0x7FF0_0000 {
        return x + x;
    }
    if k != 0 {
        let mut u;
        if hx < 0x4340_0000 {
            u = 1.0 + x;
            hu = high(u);
            k = (hu >> 20) - 1023;
            // The correction term.
            c = if k > 0 { 1.0 - (u - x) } else { x - (u - 1.0) };
            c /= u;
        } else {
            u = x;
            hu = high(u);
            k = (hu >> 20) - 1023;
            c = 0.0;
        }
        hu &= 0x000F_FFFF;
        if hu < 0x6_A09E {
            // u < sqrt(2): normalize u.
            u = with_high(u, hu | 0x3FF0_0000);
        } else {
            // Normalize u/2.
            k += 1;
            u = with_high(u, hu | 0x3FE0_0000);
            hu = (0x0010_0000 - hu) >> 2;
        }
        f = u - 1.0;
    }
    let hfsq = 0.5 * f * f;
    let kf = f64::from(k);
    if hu == 0 {
        // |f| < 2^-20
        if f == 0.0 {
            if k == 0 {
                return 0.0;
            }
            c += kf * LN2_LO;
            return kf * LN2_HI + c;
        }
        let r = hfsq * (1.0 - TWO_THIRDS * f);
        if k == 0 {
            return f - r;
        }
        return kf * LN2_HI - ((r - (kf * LN2_LO + c)) - f);
    }
    let s = f / (2.0 + f);
    let z = s * s;
    let r = z * (LG1 + z * (LG2 + z * (LG3 + z * (LG4 + z * (LG5 + z * (LG6 + z * LG7))))));
    if k == 0 {
        f - (hfsq - s * (hfsq + r))
    } else {
        kf * LN2_HI - ((hfsq - (s * (hfsq + r) + (kf * LN2_LO + c))) - f)
    }
}

/// log(1 + f) - f + f*f/2 for a reduced f, the part of the logarithm that `log2` adds its own leading terms to.
fn k_log1p(f: f64) -> f64 {
    let s = f / (2.0 + f);
    let z = s * s;
    let w = z * z;
    let t1 = w * (LG2 + w * (LG4 + w * LG6));
    let t2 = z * (LG1 + w * (LG3 + w * (LG5 + w * LG7)));
    let r = t2 + t1;
    let hfsq = 0.5 * f * f;
    s * (hfsq + r)
}

/// log2(x) = (f - f*f/2 + r) / ln2 + k, with f - f*f/2 and 1/ln2 each in two parts so the product keeps its bits.
pub(crate) fn log2(x: f64) -> f64 {
    const IVLN2HI: f64 = f64::from_bits(0x3FF7_1547_6520_0000); // 1.44269504072144627571e+00
    const IVLN2LO: f64 = f64::from_bits(0x3DE7_05FC_2EEF_A200); // 1.67517131648865118353e-10

    let mut x = x;
    let (mut hx, lx) = (high(x), low(x));

    let mut k: i32 = 0;
    if hx < 0x0010_0000 {
        // x < 2^-1022
        if ((hx & 0x7FFF_FFFF) as u32 | lx) == 0 {
            // log(+-0) = -infinity
            return f64::NEG_INFINITY;
        }
        if hx < 0 {
            // log of a negative number
            return f64::NAN;
        }
        // A subnormal number: scale x up.
        k -= 54;
        x *= TWO54;
        hx = high(x);
    }
    if hx >= 0x7FF0_0000 {
        return x + x;
    }
    if hx == 0x3FF0_0000 && lx == 0 {
        // log(1) = +0
        return 0.0;
    }
    k += (hx >> 20) - 1023;
    hx &= 0x000F_FFFF;
    let i = (hx + 0x9_5F64) & 0x10_0000;
    // Normalize x or x/2.
    x = with_high(x, hx | (i ^ 0x3FF0_0000));
    k += i >> 20;
    let y = f64::from(k);
    let f = x - 1.0;
    let hfsq = 0.5 * f * f;
    let r = k_log1p(f);

    let hi = with_low(f - hfsq, 0);
    let lo = (f - hi) - hfsq + r;
    let mut val_hi = hi * IVLN2HI;
    let mut val_lo = (lo + hi) * IVLN2LO + lo * IVLN2HI;

    // y + val_hi, with what the sum loses added to val_lo.
    let w = y + val_hi;
    val_lo += (y - w) + val_hi;
    val_hi = w;

    val_lo + val_hi
}

/// log10(x) = k*log10(2) + log(x / 2^k) / ln(10), with k chosen so that x / 2^k is in [1/2, 2).
pub(crate) fn log10(x: f64) -> f64 {
    const IVLN10: f64 = f64::from_bits(0x3FDB_CB7B_1526_E50E); // 4.34294481903251816668e-01
    const LOG10_2HI: f64 = f64::from_bits(0x3FD3_4413_509F_6000); // 3.01029995663611771306e-01
    const LOG10_2LO: f64 = f64::from_bits(0x3D59_FEF3_11F1_2B36); // 3.69423907715893078616e-13

    let mut x = x;
    let (mut hx, mut lx) = (high(x), low(x));

    let mut k: i32 = 0;
    if hx < 0x0010_0000 {
        // x < 2^-1022
        if ((hx & 0x7FFF_FFFF) as u32 | lx) == 0 {
            // log(+-0) = -infinity
            return f64::NEG_INFINITY;
        }
        if hx < 0 {
            // log of a negative number
            return f64::NAN;
        }
        // A subnormal number: scale x up.
        k -= 54;
        x *= TWO54;
        hx = high(x);
        lx = low(x);
    }
    if hx >= 0x7FF0_0000 {
        return x + x;
    }
    if hx == 0x3FF0_0000 && lx == 0 {
        // log(1) = +0
        return 0.0;
    }
    k += (hx >> 20) - 1023;

    // 1 when k is negative.
    let i = ((k as u32 & 0x8000_0000) >> 31) as i32;
    hx = (hx & 0x000F_FFFF) | ((0x3FF - i) << 20);
    let y = f64::from(k + i);
    x = from_words(hx, lx);

    let z = y * LOG10_2LO + IVLN10 * log(x);
    z + y * LOG10_2HI
}
