//! Inverse circular functions: `atan`, `atan2`, `asin`, `acos`.

use crate::tables::ATAN_C;

const PIO2_HI: f64 = f64::from_bits(0x3FF9_21FB_5444_2D18);
const PIO2_LO: f64 = f64::from_bits(0x3C91_A626_3314_5C07);
const PI_HI: f64 = f64::from_bits(0x4009_21FB_5444_2D18);
const PI_LO: f64 = f64::from_bits(0x3CA1_A626_3314_5C07);
/// `tan(π/8) = √2 − 1`.
const TAN_PI_8: f64 = f64::from_bits(0x3FDA_8279_99FC_EF34);

fn nan_of(x: f64) -> f64 {
    x / x
}

fn atan_poly(z: f64) -> f64 {
    let u = z * z;
    let mut p = ATAN_C[ATAN_C.len() - 1];
    for &c in ATAN_C.iter().rev().skip(1) {
        p = c + u * p;
    }
    z * p
}

/// The arctangent of `x`.
pub fn atan(x: f64) -> f64 {
    if x.is_nan() || x == 0.0 {
        return x;
    }
    let sign = if x.is_sign_negative() { -1.0 } else { 1.0 };
    let ax = x.abs();
    if ax.is_infinite() {
        return sign * (PIO2_HI + PIO2_LO);
    }
    if ax > 1.0 {
        let a = atan(1.0 / ax);
        return sign * ((PIO2_HI - a) + PIO2_LO);
    }
    if ax > TAN_PI_8 {
        let z = (ax - 1.0) / (ax + 1.0);
        let a = atan_poly(z);
        return sign * ((PIO2_HI * 0.5 + a) + PIO2_LO * 0.5);
    }
    sign * atan_poly(ax)
}

/// Two-argument arctangent, with the signs the language requires of zeros and infinities.
pub fn atan2(y: f64, x: f64) -> f64 {
    if x.is_nan() || y.is_nan() {
        return nan_of(x + y);
    }
    let x_neg = x.is_sign_negative();
    if y == 0.0 {
        return if x_neg { PI_HI.copysign(y) } else { y };
    }
    if x == 0.0 {
        return (PIO2_HI + PIO2_LO).copysign(y);
    }
    if x.is_infinite() || y.is_infinite() {
        if x.is_infinite() && y.is_infinite() {
            let base = if x_neg {
                3.0 * (PI_HI / 4.0)
            } else {
                PI_HI / 4.0
            };
            return base.copysign(y);
        }
        if y.is_infinite() {
            return (PIO2_HI + PIO2_LO).copysign(y);
        }
        if !x_neg {
            return 0.0f64.copysign(y);
        }
        return PI_HI.copysign(y);
    }
    let a = atan(y / x);
    if !x_neg {
        a
    } else if y.is_sign_negative() {
        a - (PI_HI + PI_LO)
    } else {
        a + (PI_HI + PI_LO)
    }
}

/// The arcsine of `x`.
pub fn asin(x: f64) -> f64 {
    if x.is_nan() || x == 0.0 {
        return x;
    }
    let ax = x.abs();
    if ax > 1.0 {
        return f64::NAN;
    }
    if ax == 1.0 {
        return (PIO2_HI + PIO2_LO).copysign(x);
    }
    // asin(x) = atan(x / sqrt(1-x^2)), with 1-x^2 as (1-|x|)(1+|x|) to limit cancellation.
    let s = ((1.0 - ax) * (1.0 + ax)).sqrt();
    atan(x / s)
}

/// The arccosine of `x`.
pub fn acos(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    if !(-1.0..=1.0).contains(&x) {
        return f64::NAN;
    }
    if x == 1.0 {
        return 0.0;
    }
    if x == -1.0 {
        return PI_HI + PI_LO;
    }
    if x.abs() < 0.5 {
        return (PIO2_HI - asin(x)) + PIO2_LO;
    }
    if x > 0.0 {
        2.0 * asin(((1.0 - x) * 0.5).sqrt())
    } else {
        (PI_HI - 2.0 * asin(((1.0 + x) * 0.5).sqrt())) + PI_LO
    }
}
