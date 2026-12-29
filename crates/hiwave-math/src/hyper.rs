//! Hyperbolic functions and their inverses, built on `exp`, `expm1`, `log` and `log1p`.

use crate::exp::{exp, expm1, LN2_HI, LN2_LO};
use crate::log::{log, log1p};

const LN2: f64 = f64::from_bits(0x3FE6_2E42_FEFA_39EF);

/// Hyperbolic sine.
pub fn sinh(x: f64) -> f64 {
    if x.is_nan() || x.is_infinite() || x == 0.0 {
        return x;
    }
    let ax = x.abs();
    let y = if ax < 1.0 {
        let t = expm1(ax);
        0.5 * (t + t / (t + 1.0))
    } else if ax < 22.0 {
        let t = exp(ax);
        0.5 * (t - 1.0 / t)
    } else {
        0.5 * exp(ax)
    };
    y.copysign(x)
}

/// Hyperbolic cosine.
pub fn cosh(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    let ax = x.abs();
    if ax.is_infinite() {
        return f64::INFINITY;
    }
    if ax < 22.0 {
        let t = exp(ax);
        0.5 * (t + 1.0 / t)
    } else {
        0.5 * exp(ax)
    }
}

/// Hyperbolic tangent.
pub fn tanh(x: f64) -> f64 {
    if x.is_nan() || x == 0.0 {
        return x;
    }
    let ax = x.abs();
    if ax > 20.0 {
        return 1.0f64.copysign(x);
    }
    if ax < 1.0 {
        let t = expm1(2.0 * ax);
        (t / (t + 2.0)).copysign(x)
    } else {
        let t = exp(2.0 * ax);
        ((t - 1.0) / (t + 1.0)).copysign(x)
    }
}

/// Inverse hyperbolic sine.
pub fn asinh(x: f64) -> f64 {
    if x.is_nan() || x.is_infinite() || x == 0.0 {
        return x;
    }
    let ax = x.abs();
    let y = if ax < f64::from_bits(0x3E30_0000_0000_0000) {
        ax
    } else if ax > f64::from_bits(0x41B0_0000_0000_0000) {
        log(ax) + LN2
    } else if ax < 2.0 {
        log1p(ax + ax * ax / (1.0 + (1.0 + ax * ax).sqrt()))
    } else {
        log(2.0 * ax + 1.0 / ((ax * ax + 1.0).sqrt() + ax))
    };
    y.copysign(x)
}

/// Inverse hyperbolic cosine.
pub fn acosh(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    if x < 1.0 {
        return f64::NAN;
    }
    if x == 1.0 {
        return 0.0;
    }
    if x.is_infinite() {
        return x;
    }
    if x > f64::from_bits(0x41B0_0000_0000_0000) {
        log(x) + LN2_HI + LN2_LO
    } else if x < 2.0 {
        let t = x - 1.0;
        log1p(t + (2.0 * t + t * t).sqrt())
    } else {
        log(2.0 * x - 1.0 / (x + (x * x - 1.0).sqrt()))
    }
}

/// Inverse hyperbolic tangent.
pub fn atanh(x: f64) -> f64 {
    if x.is_nan() || x == 0.0 {
        return x;
    }
    let ax = x.abs();
    if ax > 1.0 {
        return f64::NAN;
    }
    if ax == 1.0 {
        return f64::INFINITY.copysign(x);
    }
    let y = if ax < 0.5 {
        0.5 * log1p(2.0 * ax / (1.0 - ax))
    } else {
        0.5 * log((1.0 + ax) / (1.0 - ax))
    };
    y.copysign(x)
}
