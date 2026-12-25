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

//! The hyperbolic functions and their inverses, which are built on `exp`, `expm1`, `log` and `log1p`.

use super::{exp, expm1, high, log, log1p, low, with_high};

const HUGE: f64 = f64::from_bits(0x7E37_E43C_8800_759C); // 1.0e+300
const LN2: f64 = f64::from_bits(0x3FE6_2E42_FEFA_39EF); // 6.93147180559945286227e-01

/// acosh(x) = log(x + sqrt(x^2 - 1)), in the three forms that keep it accurate.
pub(crate) fn acosh(x: f64) -> f64 {
    let (hx, lx) = (high(x), low(x));
    if hx < 0x3FF0_0000 {
        // x < 1
        f64::NAN
    } else if hx >= 0x41B0_0000 {
        // x > 2^28
        if hx >= 0x7FF0_0000 {
            // x is infinite or NaN
            x + x
        } else {
            // acosh(huge) = log(2x)
            log(x) + LN2
        }
    } else if ((hx - 0x3FF0_0000) as u32 | lx) == 0 {
        // acosh(1) = 0
        0.0
    } else if hx > 0x4000_0000 {
        // 2^28 > x > 2
        let t = x * x;
        log(2.0 * x - 1.0 / (x + (t - 1.0).sqrt()))
    } else {
        // 1 < x < 2
        let t = x - 1.0;
        log1p(t + (2.0 * t + t * t).sqrt())
    }
}

/// asinh(x) = sign(x) * log(|x| + sqrt(x^2 + 1)), in the three forms that keep it accurate.
pub(crate) fn asinh(x: f64) -> f64 {
    let hx = high(x);
    let ix = hx & 0x7FFF_FFFF;
    if ix >= 0x7FF0_0000 {
        // x is infinite or NaN
        return x + x;
    }
    if ix < 0x3E30_0000 {
        // |x| < 2^-28
        if HUGE + x > 1.0 {
            return x;
        }
    }
    let w = if ix > 0x41B0_0000 {
        // |x| > 2^28
        log(x.abs()) + LN2
    } else if ix > 0x4000_0000 {
        // 2^28 > |x| > 2
        let t = x.abs();
        log(2.0 * t + 1.0 / ((x * x + 1.0).sqrt() + t))
    } else {
        // 2 > |x| > 2^-28
        let t = x * x;
        log1p(x.abs() + t / (1.0 + (1.0 + t).sqrt()))
    };
    if hx > 0 {
        w
    } else {
        -w
    }
}

/// atanh(x) = 0.5 * log1p(2x / (1 - x)), with the sign of x put back afterwards.
pub(crate) fn atanh(x: f64) -> f64 {
    let (hx, lx) = (high(x), low(x));
    let ix = hx & 0x7FFF_FFFF;
    if (ix as u32 | ((lx | lx.wrapping_neg()) >> 31)) > 0x3FF0_0000 {
        // |x| > 1
        return f64::NAN;
    }
    if ix == 0x3FF0_0000 {
        return if x > 0.0 { f64::INFINITY } else { f64::NEG_INFINITY };
    }
    if ix < 0x3E30_0000 && (HUGE + x) > 0.0 {
        // |x| < 2^-28
        return x;
    }
    let x = with_high(x, ix);
    let t = if ix < 0x3FE0_0000 {
        // |x| < 0.5
        let t = x + x;
        0.5 * log1p(t + t * x / (1.0 - x))
    } else {
        0.5 * log1p((x + x) / (1.0 - x))
    };
    if hx >= 0 {
        t
    } else {
        -t
    }
}

/// The largest |x| for which `cosh` and `sinh` are finite.
const OVERFLOW: f64 = f64::from_bits(0x4086_33CE_8FB9_F87D); // 710.4758600739439

/// cosh(x) = (exp(x) + 1/exp(x)) / 2, with `expm1` for a small x and half of `exp` for a large one.
pub(crate) fn cosh(x: f64) -> f64 {
    let ix = high(x) & 0x7FFF_FFFF;

    // |x| in [0, 0.5*ln2]: 1 + expm1(|x|)^2 / (2*exp(|x|))
    if ix < 0x3FD6_2E43 {
        let t = expm1(x.abs());
        let w = 1.0 + t;
        // For |x| < 2^-55, cosh(x) = 1.
        if ix < 0x3C80_0000 {
            return w;
        }
        return 1.0 + (t * t) / (w + w);
    }

    // |x| in [0.5*ln2, 22]: (exp(|x|) + 1/exp(|x|)) / 2
    if ix < 0x4036_0000 {
        let t = exp(x.abs());
        return 0.5 * t + 0.5 / t;
    }

    // |x| in [22, log(largest double)]: half of exp(|x|)
    if ix < 0x4086_2E42 {
        return 0.5 * exp(x.abs());
    }

    // |x| in [log(largest double), the overflow threshold]
    if x.abs() <= OVERFLOW {
        let w = exp(0.5 * x.abs());
        let t = 0.5 * w;
        return t * w;
    }

    // x is infinite or NaN
    if ix >= 0x7FF0_0000 {
        return x * x;
    }

    // |x| is past the overflow threshold.
    HUGE * HUGE
}

/// sinh(x) = sign(x) * (E + E/(E + 1)) / 2 where E = expm1(|x|), and half of `exp` for a large x.
pub(crate) fn sinh(x: f64) -> f64 {
    const TWO_M28: f64 = f64::from_bits(0x3E30_0000_0000_0000); // 3.725290298461914e-9
    const LOG_MAXD: f64 = f64::from_bits(0x4086_2E42_0000_0000); // 709.7822265625
    const SHUGE: f64 = f64::from_bits(0x7FAC_7B1F_3CAC_7433); // 1.0e307

    let h = if x < 0.0 { -0.5 } else { 0.5 };
    // |x| in [0, 22]
    let ax = x.abs();
    if ax < 22.0 {
        // For |x| < 2^-28, sinh(x) = x.
        if ax < TWO_M28 {
            return x;
        }
        let t = expm1(ax);
        if ax < 1.0 {
            return h * (2.0 * t - t * t / (t + 1.0));
        }
        return h * (t + t / (t + 1.0));
    }
    // |x| in [22, log(largest double)]: half of exp(|x|)
    if ax < LOG_MAXD {
        return h * exp(ax);
    }
    // |x| in [log(largest double), the overflow threshold]
    if ax <= OVERFLOW {
        let w = exp(0.5 * ax);
        let t = h * w;
        return t * w;
    }
    // |x| is past the overflow threshold, or x is NaN: infinity of the right sign, or NaN.
    x * SHUGE
}
