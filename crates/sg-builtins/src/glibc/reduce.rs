//! Argument reduction: `|x| = n·π/2 + r` with `|r| ≤ π/4`, `n` kept modulo 4.

use super::consts::{PIO2_HI, PIO2_LO, PIO2_PIECES, PIO4, TWO_OVER_PI, TWO_OVER_PI_F64};
use super::kernel::{dd_add, dd_add_f64, dd_mul, dd_mul_f64, dd_neg, two_sum, Dd};

/// Cody–Waite is used below this absolute value; above it, Payne–Hanek.
const MEDIUM_LIMIT: f64 = 1_048_576.0; // 2^20

/// Reduce a finite positive `x`. Returns `(n mod 4, r)`.
pub(super) fn reduce(x: f64) -> (i32, Dd) {
    if x <= PIO4 {
        return (0, Dd::from_f64(x));
    }
    if x < MEDIUM_LIMIT {
        cody_waite(x)
    } else {
        payne_hanek(x)
    }
}

fn cody_waite(x: f64) -> (i32, Dd) {
    let n = (x * TWO_OVER_PI_F64).round() as i64;
    let fn_ = n as f64;
    let mut r = Dd::from_f64(x);
    for &piece in &PIO2_PIECES {
        r = dd_add(r, dd_neg(dd_mul_f64(Dd::from_f64(piece), fn_)));
    }
    let mut n = n;
    // A rounded `n` can land one off when `x` is close to a half-integer multiple of π/2.
    if r.hi > PIO4 {
        n += 1;
        r = dd_add(
            r,
            dd_neg(Dd {
                hi: PIO2_HI,
                lo: PIO2_LO,
            }),
        );
    } else if r.hi < -PIO4 {
        n -= 1;
        r = dd_add(
            r,
            Dd {
                hi: PIO2_HI,
                lo: PIO2_LO,
            },
        );
    }
    ((n as i32) & 3, r)
}

const FRAC_BITS: u32 = 128;
const LIMBS: usize = 24;

/// First `nbits` of 2/π as a little-endian integer `floor(2/π · 2^nbits)`.
fn two_over_pi_int(nbits: usize) -> [u64; LIMBS] {
    let mut out = [0u64; LIMBS];
    for i in 0..nbits {
        let src_i = i / 64;
        let src_off = i % 64;
        let bit = if src_i < TWO_OVER_PI.len() {
            (TWO_OVER_PI[src_i] >> (63 - src_off)) & 1
        } else {
            0
        };
        // bit i of the stream is the bit of weight 2^(nbits-1-i)
        let weight = nbits - 1 - i;
        if bit != 0 {
            out[weight / 64] |= 1u64 << (weight % 64);
        }
    }
    out
}

fn mul_u53(mant: u64, w: &[u64; LIMBS], nbits: usize) -> [u64; LIMBS] {
    let used = nbits.div_ceil(64).max(1);
    let mut out = [0u64; LIMBS];
    let mut carry = 0u128;
    for i in 0..used {
        let p = (mant as u128) * (w[i] as u128) + carry;
        out[i] = p as u64;
        carry = p >> 64;
    }
    if used < LIMBS {
        out[used] = carry as u64;
        if used + 1 < LIMBS {
            out[used + 1] = (carry >> 64) as u64;
        }
    }
    out
}

fn shr_bits(src: &[u64; LIMBS], drop: u32) -> [u64; LIMBS] {
    let mut out = [0u64; LIMBS];
    if drop == 0 {
        return *src;
    }
    let limb_drop = (drop / 64) as usize;
    let bit_drop = drop % 64;
    for i in 0..LIMBS {
        let lo_i = i + limb_drop;
        let hi_i = lo_i + 1;
        let lo = if lo_i < LIMBS { src[lo_i] } else { 0 };
        let hi = if hi_i < LIMBS { src[hi_i] } else { 0 };
        out[i] = if bit_drop == 0 {
            lo
        } else {
            (lo >> bit_drop) | (hi << (64 - bit_drop))
        };
    }
    out
}

fn shl_bits(src: &[u64; LIMBS], up: u32) -> [u64; LIMBS] {
    let mut out = [0u64; LIMBS];
    if up == 0 {
        return *src;
    }
    let limb_up = (up / 64) as usize;
    let bit_up = up % 64;
    for i in (0..LIMBS).rev() {
        if i < limb_up {
            out[i] = 0;
            continue;
        }
        let lo_i = i - limb_up;
        let hi_i = lo_i.wrapping_sub(1);
        let lo = src[lo_i];
        let hi = if lo_i > 0 { src[hi_i] } else { 0 };
        out[i] = if bit_up == 0 {
            lo
        } else {
            (lo << bit_up) | (hi >> (64 - bit_up))
        };
    }
    out
}

fn bit(src: &[u64; LIMBS], i: u32) -> u64 {
    let limb = (i / 64) as usize;
    if limb >= LIMBS {
        0
    } else {
        (src[limb] >> (i % 64)) & 1
    }
}

fn u128_to_dd(x: u128) -> Dd {
    let hi = (x >> 64) as u64;
    let lo = x as u64;
    let a = ((hi >> 32) as f64) * 18_446_744_073_709_551_616.0 * 4_294_967_296.0; // 2^64 * 2^32 = 2^96
    let b = ((hi & 0xffff_ffff) as f64) * 18_446_744_073_709_551_616.0; // 2^64
    let c = lo as f64;
    let s = two_sum(a, b);
    dd_add_f64(s, c)
}

fn payne_hanek(x: f64) -> (i32, Dd) {
    let bits = x.to_bits();
    let biased = ((bits >> 52) & 0x7ff) as i32;
    let frac = bits & ((1u64 << 52) - 1);
    let (mant, e) = if biased == 0 {
        let mut m = frac;
        let mut exp = -1022;
        if m == 0 {
            return (0, Dd::from_f64(0.0));
        }
        while m < (1u64 << 52) {
            m <<= 1;
            exp -= 1;
        }
        (m, exp)
    } else {
        (frac | (1u64 << 52), biased - 1023)
    };

    // x = mant · 2^(e-52)
    // x · 2/π ≈ mant · floor(2/π · 2^N) · 2^(e-52-N)
    let extra = 64i32;
    let n_bits = (e - 52 + FRAC_BITS as i32 + extra).max(FRAC_BITS as i32 + extra) as usize;
    let n_bits = n_bits.min(TWO_OVER_PI.len() * 64);
    let w = two_over_pi_int(n_bits);
    let p = mul_u53(mant, &w, n_bits);

    // Y = x·2/π · 2^FRAC_BITS  ≈  P · 2^(e-52-N+FRAC_BITS)
    let sh = e - 52 - n_bits as i32 + FRAC_BITS as i32;
    let y = if sh >= 0 {
        shl_bits(&p, sh as u32)
    } else {
        shr_bits(&p, (-sh) as u32)
    };

    // Low 128 bits of Y are the fractional field; bits 128 and 129 are n mod 4.
    let frac = (y[0] as u128) | ((y[1] as u128) << 64);
    let orig = bit(&y, FRAC_BITS) | (bit(&y, FRAC_BITS + 1) << 1);
    let half = 1u128 << 127;
    let round_up = if frac > half {
        true
    } else if frac < half {
        false
    } else {
        orig & 1 == 1
    };
    let n = if round_up { (orig + 1) & 3 } else { orig };
    let (neg, mag) = if round_up {
        (true, frac.wrapping_neg())
    } else {
        (false, frac)
    };

    // mag / 2^128 * π/2
    let mut r = u128_to_dd(mag);
    // multiply by 2^{-128}
    // 2^-128
    r.hi *= f64::from_bits(0x37F0_0000_0000_0000);
    r.lo *= f64::from_bits(0x37F0_0000_0000_0000);
    r = dd_mul(
        r,
        Dd {
            hi: PIO2_HI,
            lo: PIO2_LO,
        },
    );
    if neg {
        r = dd_neg(r);
    }
    (n as i32, r)
}
