//! Double-double arithmetic and the sine/cosine kernel on a reduced argument.

use super::consts::{COS_DD, SIN_DD};

/// A value as the unevaluated sum `hi + lo`, with `|lo|` at most half an ulp of `hi` after normalisation.
#[derive(Clone, Copy, Debug)]
pub(super) struct Dd {
    pub hi: f64,
    pub lo: f64,
}

impl Dd {
    #[inline]
    pub(super) fn from_f64(x: f64) -> Self {
        Self { hi: x, lo: 0.0 }
    }

    #[inline]
    pub(super) fn to_f64(self) -> f64 {
        self.hi + self.lo
    }
}

/// Knuth's two-sum: `s + e` is exactly `a + b`.
#[inline]
pub(super) fn two_sum(a: f64, b: f64) -> Dd {
    let s = a + b;
    let bb = s - a;
    Dd {
        hi: s,
        lo: (a - (s - bb)) + (b - bb),
    }
}

/// Normalise so that `hi` holds the rounded sum.
#[inline]
pub(super) fn renorm(hi: f64, lo: f64) -> Dd {
    two_sum(hi, lo)
}

#[inline]
pub(super) fn dd_add(a: Dd, b: Dd) -> Dd {
    let s = two_sum(a.hi, b.hi);
    renorm(s.hi, s.lo + a.lo + b.lo)
}

#[inline]
pub(super) fn dd_add_f64(a: Dd, x: f64) -> Dd {
    let s = two_sum(a.hi, x);
    renorm(s.hi, s.lo + a.lo)
}

#[inline]
pub(super) fn dd_mul(a: Dd, b: Dd) -> Dd {
    let p = a.hi * b.hi;
    let e = a.hi.mul_add(b.hi, -p) + a.hi * b.lo + a.lo * b.hi + a.lo * b.lo;
    renorm(p, e)
}

#[inline]
pub(super) fn dd_mul_f64(a: Dd, x: f64) -> Dd {
    let p = a.hi * x;
    let e = a.hi.mul_add(x, -p) + a.lo * x;
    renorm(p, e)
}

#[inline]
pub(super) fn dd_neg(a: Dd) -> Dd {
    Dd {
        hi: -a.hi,
        lo: -a.lo,
    }
}

/// Horner evaluation of a double-double polynomial in `z`.
fn horner(z: Dd, coeffs: &[(f64, f64)]) -> Dd {
    let mut p = Dd::from_f64(0.0);
    for &(hi, lo) in coeffs.iter().rev() {
        p = dd_mul(p, z);
        p = dd_add(p, Dd { hi, lo });
    }
    p
}

/// Sine and cosine of `r.hi + r.lo`, for `|r|` at most a little above π/4.
pub(super) fn kernel(r: Dd) -> (Dd, Dd) {
    let z = dd_mul(r, r);
    // sin = r + r * z * P(z)
    let p = horner(z, &SIN_DD);
    let rz = dd_mul(r, z);
    let corr = dd_mul(rz, p);
    let s = dd_add(r, corr);
    // cos = 1 + z * Q(z)
    let q = horner(z, &COS_DD);
    let zq = dd_mul(z, q);
    let c = dd_add_f64(zq, 1.0);
    (s, c)
}
