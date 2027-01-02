//! `Math.pow`, following the language's special cases, then integer powering or `exp(y·log|x|)`.

use crate::exp::{exp_dd, ldexp};
use crate::kernel::two_prod;
use crate::log::log_dd;

fn is_integer(y: f64) -> bool {
    y.is_finite() && y == y.trunc()
}

/// Every finite integer with magnitude at least `2^53` is even: the ULP is at least 2.
fn is_odd_integer(y: f64) -> bool {
    is_integer(y) && y.abs() < 9_007_199_254_740_992.0 && (y.abs() as u64) % 2 == 1
}

/// `x` raised to `y`, with ECMAScript `Math.pow` special cases.
pub fn pow(x: f64, y: f64) -> f64 {
    if y.is_nan() {
        return f64::NAN;
    }
    if y == 0.0 {
        return 1.0;
    }
    if x.is_nan() {
        return f64::NAN;
    }
    let ax = x.abs();
    if ax == 1.0 && y.is_infinite() {
        return f64::NAN;
    }
    if ax == 1.0 && y.is_finite() {
        if x > 0.0 {
            return 1.0;
        }
        if is_odd_integer(y) {
            return -1.0;
        }
        if is_integer(y) {
            return 1.0;
        }
        return f64::NAN;
    }

    let y_int = is_integer(y);
    let odd = is_odd_integer(y);

    if x == 0.0 {
        if y < 0.0 {
            return if x.is_sign_negative() && odd {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            };
        }
        return if x.is_sign_negative() && odd { x } else { 0.0 };
    }
    if x.is_infinite() {
        if y > 0.0 {
            return if x.is_sign_negative() && odd {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            };
        }
        return if x.is_sign_negative() && odd {
            -0.0
        } else {
            0.0
        };
    }
    if y.is_infinite() {
        if ax > 1.0 {
            return if y > 0.0 { f64::INFINITY } else { 0.0 };
        }
        return if y > 0.0 { 0.0 } else { f64::INFINITY };
    }
    if y == 2.0 {
        return x * x;
    }
    if x < 0.0 {
        if !y_int {
            return f64::NAN;
        }
        let r = pow(ax, y);
        return if odd { -r } else { r };
    }
    if y == 0.5 {
        return x.sqrt();
    }
    if y_int {
        if x == 2.0 && y.abs() <= 2097.0 {
            return ldexp(1.0, y as i32);
        }
        if x == 10.0 {
            if y > 308.0 {
                return f64::INFINITY;
            }
            if y < -323.0 {
                return 0.0;
            }
            return pow10(y as i32);
        }
        if y.abs() <= 1024.0 {
            if let Some(r) = pow_int(x, y as i64) {
                return r;
            }
        }
    }
    let (lh, ll) = log_dd(x);
    let (ph, pe) = two_prod(y, lh);
    exp_dd(ph, pe + y * ll)
}

/// Correctly rounded `10^k` for `k` in `-323..=308`, via the decimal parser.
fn pow10(k: i32) -> f64 {
    let mut buf = [0u8; 8];
    buf[0] = b'1';
    buf[1] = b'e';
    let mut i = 2;
    let mut n = k;
    if n < 0 {
        buf[i] = b'-';
        i += 1;
        n = -n;
    }
    if n >= 100 {
        buf[i] = b'0' + (n / 100) as u8;
        i += 1;
        n %= 100;
        buf[i] = b'0' + (n / 10) as u8;
        i += 1;
        buf[i] = b'0' + (n % 10) as u8;
        i += 1;
    } else if n >= 10 {
        buf[i] = b'0' + (n / 10) as u8;
        i += 1;
        buf[i] = b'0' + (n % 10) as u8;
        i += 1;
    } else {
        buf[i] = b'0' + n as u8;
        i += 1;
    }
    crate::parse::parse_decimal(&buf[..i]).unwrap_or(f64::NAN)
}

/// Square-and-multiply. `None` when the integer result overflowed or underflowed and `exp(y·log)` should finish.
fn pow_int(mut base: f64, mut n: i64) -> Option<f64> {
    let neg = n < 0;
    if neg {
        n = n.wrapping_neg();
        if n < 0 {
            return None;
        }
    }
    let mut acc = 1.0;
    while n != 0 {
        if n & 1 != 0 {
            acc *= base;
            if !acc.is_finite() || acc == 0.0 {
                return None;
            }
        }
        n >>= 1;
        if n != 0 {
            base *= base;
            if !base.is_finite() || base == 0.0 {
                return None;
            }
        }
    }
    if neg {
        let r = 1.0 / acc;
        if r == 0.0 || !r.is_finite() {
            None
        } else {
            Some(r)
        }
    } else {
        Some(acc)
    }
}
