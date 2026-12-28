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

//! The remainder of a number divided by pi/2, for `tan`.

use super::{from_words, high, low};

/// 2/pi in 24-bit pieces: 396 hexadecimal digits.
const TWO_OVER_PI: [i32; 66] = [
    0xA2F983, 0x6E4E44, 0x1529FC, 0x2757D1, 0xF534DD, 0xC0DB62, 0x95993C, 0x439041, 0xFE5163, 0xABDEBB, 0xC561B7,
    0x246E3A, 0x424DD2, 0xE00649, 0x2EEA09, 0xD1921C, 0xFE1DEB, 0x1CB129, 0xA73EE8, 0x8235F5, 0x2EBB44, 0x84E99C,
    0x7026B4, 0x5F7E41, 0x3991D6, 0x398353, 0x39F49C, 0x845F8B, 0xBDF928, 0x3B1FF8, 0x97FFDE, 0x05980F, 0xEF2F11,
    0x8B5A0A, 0x6D1F6D, 0x367ECF, 0x27CB09, 0xB74F46, 0x3F669E, 0x5FEA2D, 0x7527BA, 0xC7EBE5, 0xF17B3D, 0x0739F7,
    0x8A5292, 0xEA6BFB, 0x5FB11F, 0x8D5D08, 0x560330, 0x46FC7B, 0x6BABF0, 0xCFBC20, 0x9AF436, 0x1DA9E3, 0x91615E,
    0xE61B08, 0x659985, 0x5F14A0, 0x68408D, 0xFFD880, 0x4D7327, 0x310606, 0x1556CA, 0x73A8C9, 0x60E27B, 0xC08C6B,
];

/// The high words of the first 32 multiples of pi/2: near one of them the quick reduction cancels too much.
const NPIO2_HW: [i32; 32] = [
    0x3FF921FB, 0x400921FB, 0x4012D97C, 0x401921FB, 0x401F6A7A, 0x4022D97C, 0x4025FDBB, 0x402921FB, 0x402C463A,
    0x402F6A7A, 0x4031475C, 0x4032D97C, 0x40346B9C, 0x4035FDBB, 0x40378FDB, 0x403921FB, 0x403AB41B, 0x403C463A,
    0x403DD85A, 0x403F6A7A, 0x40407E4C, 0x4041475C, 0x4042106C, 0x4042D97C, 0x4043A28C, 0x40446B9C, 0x404534AC,
    0x4045FDBB, 0x4046C6CB, 0x40478FDB, 0x404858EB, 0x404921FB,
];

const TWO24: f64 = f64::from_bits(0x4170_0000_0000_0000); // 1.67772160000000000000e+07
const TWON24: f64 = f64::from_bits(0x3E70_0000_0000_0000); // 5.96046447753906250000e-08
/// 53 bits of 2/pi.
const INVPIO2: f64 = f64::from_bits(0x3FE4_5F30_6DC9_C883); // 6.36619772367581382433e-01
/// The first 33 bits of pi/2, and pi/2 less that.
const PIO2_1: f64 = f64::from_bits(0x3FF9_21FB_5440_0000); // 1.57079632673412561417e+00
const PIO2_1T: f64 = f64::from_bits(0x3DD0_B461_1A62_6331); // 6.07710050650619224932e-11
/// The second 33 bits of pi/2, and pi/2 less the first two parts.
const PIO2_2: f64 = f64::from_bits(0x3DD0_B461_1A60_0000); // 6.07710050630396597660e-11
const PIO2_2T: f64 = f64::from_bits(0x3BA3_198A_2E03_7073); // 2.02226624879595063154e-21
/// The third 33 bits of pi/2, and pi/2 less the first three parts.
const PIO2_3: f64 = f64::from_bits(0x3BA3_198A_2E00_0000); // 2.02226624871116645580e-21
const PIO2_3T: f64 = f64::from_bits(0x397B_839A_2520_49C1); // 8.47842766036889956997e-32

/// `x` less the nearest multiple of pi/2, as a number and its tail, with that multiple (for a large `x` only its
/// last three bits, which is all its users read).
pub(super) fn rem_pio2(x: f64) -> (i32, [f64; 2]) {
    let mut y = [0.0; 2];
    let hx = high(x);
    let ix = hx & 0x7FFF_FFFF;
    if ix <= 0x3FE9_21FB {
        // |x| <= pi/4: nothing to do.
        return (0, [x, 0.0]);
    }
    if ix < 0x4002_D97C {
        // |x| < 3pi/4: n is 1 or -1.
        if hx > 0 {
            let mut z = x - PIO2_1;
            if ix != 0x3FF9_21FB {
                // 33 + 53 bits of pi are enough.
                y[0] = z - PIO2_1T;
                y[1] = (z - y[0]) - PIO2_1T;
            } else {
                // Near pi/2: 33 + 33 + 53 bits of pi.
                z -= PIO2_2;
                y[0] = z - PIO2_2T;
                y[1] = (z - y[0]) - PIO2_2T;
            }
            return (1, y);
        }
        let mut z = x + PIO2_1;
        if ix != 0x3FF9_21FB {
            y[0] = z + PIO2_1T;
            y[1] = (z - y[0]) + PIO2_1T;
        } else {
            z += PIO2_2;
            y[0] = z + PIO2_2T;
            y[1] = (z - y[0]) + PIO2_2T;
        }
        return (-1, y);
    }
    if ix <= 0x4139_21FB {
        // |x| <= 2^19 * (pi/2): medium size.
        let mut t = x.abs();
        let n = (t * INVPIO2 + 0.5) as i32;
        let fn_ = f64::from(n);
        let mut r = t - fn_ * PIO2_1;
        // The first round is good to 85 bits.
        let mut w = fn_ * PIO2_1T;
        if n < 32 && ix != NPIO2_HW[(n - 1) as usize] {
            // No cancellation.
            y[0] = r - w;
        } else {
            let j = ix >> 20;
            y[0] = r - w;
            let mut i = j - ((high(y[0]) as u32 >> 20) & 0x7FF) as i32;
            if i > 16 {
                // A second round, good to 118 bits.
                t = r;
                w = fn_ * PIO2_2;
                r = t - w;
                w = fn_ * PIO2_2T - ((t - r) - w);
                y[0] = r - w;
                i = j - ((high(y[0]) as u32 >> 20) & 0x7FF) as i32;
                if i > 49 {
                    // A third, good to 151 bits, which covers every case.
                    t = r;
                    w = fn_ * PIO2_3;
                    r = t - w;
                    w = fn_ * PIO2_3T - ((t - r) - w);
                    y[0] = r - w;
                }
            }
        }
        y[1] = (r - y[0]) - w;
        if hx < 0 {
            return (-n, [-y[0], -y[1]]);
        }
        return (n, y);
    }
    // Every other argument is large.
    if ix >= 0x7FF0_0000 {
        // x is infinite or NaN.
        #[allow(clippy::eq_op)]
        let nan = x - x;
        return (0, [nan, nan]);
    }
    // z = |x| scaled so that its exponent is 23.
    let e0 = (ix >> 20) - 1046;
    let mut z = from_words(ix.wrapping_sub(((e0 as u32) << 20) as i32), low(x));
    let mut tx = [0.0; 3];
    for piece in tx.iter_mut().take(2) {
        *piece = f64::from(z as i32);
        z = (z - *piece) * TWO24;
    }
    tx[2] = z;
    // Leave out the pieces that are zero.
    let mut nx = 3;
    while tx[nx - 1] == 0.0 {
        nx -= 1;
    }
    let (n, y) = kernel_rem_pio2(&tx[..nx], e0);
    if hx < 0 {
        return (-n, [-y[0], -y[1]]);
    }
    (n, y)
}

/// pi/2 in pieces of 24 bits or so.
const PIO2: [f64; 8] = [
    f64::from_bits(0x3FF9_21FB_4000_0000), // 1.57079625129699707031e+00
    f64::from_bits(0x3E74_442D_0000_0000), // 7.54978941586159635335e-08
    f64::from_bits(0x3CF8_4698_8000_0000), // 5.39030252995776476554e-15
    f64::from_bits(0x3B78_CC51_6000_0000), // 3.28200341580791294123e-22
    f64::from_bits(0x39F0_1B83_8000_0000), // 1.27065575308067607349e-29
    f64::from_bits(0x387A_2520_4000_0000), // 1.22933308981111328932e-36
    f64::from_bits(0x36E3_8222_8000_0000), // 2.73370053816464559624e-44
    f64::from_bits(0x3569_F31D_0000_0000), // 2.16741683877804819444e-51
];

/// The number of terms of 2/pi to start with. The C takes it from a table by the precision asked for; the one
/// caller here asks for a double and its tail (the C's `prec` of 2), and only that case is kept.
const JK: usize = 4;

/// The remainder for a large argument. `x` holds a positive number as up to three 24-bit integers in doubles, most
/// significant first, the first scaled by 2^`e0`. The product with as many terms of 2/pi as needed is worked out
/// in 24-bit pieces, the whole quarter turns are dropped, and what is left is multiplied by pi/2. Returns the
/// last three bits of the number of quarter turns, and the remainder with its tail.
#[allow(clippy::needless_range_loop)] // The loops keep the C's indices, which mostly address two arrays at once.
fn kernel_rem_pio2(x: &[f64], e0: i32) -> (i32, [f64; 2]) {
    let mut iq = [0_i32; 20];
    let mut f = [0.0_f64; 20];
    let mut fq = [0.0_f64; 20];
    let mut q = [0.0_f64; 20];
    let jp = JK;

    // jx, jv and q0; note that 3 > q0.
    let jx = x.len() - 1;
    let jv = ((e0 - 3) / 24).max(0) as usize;
    let mut q0 = e0 - 24 * (jv as i32 + 1);

    // f[0] up to f[jx + JK], where f[jx + JK] is the term jv + JK of 2/pi.
    let m = jx + JK;
    for i in 0..=m {
        // The C's j = jv - jx + i, which is negative for the first terms.
        f[i] = if jv + i < jx { 0.0 } else { f64::from(TWO_OVER_PI[jv + i - jx]) };
    }

    // q[0] up to q[JK].
    for i in 0..=JK {
        let mut fw = 0.0;
        for j in 0..=jx {
            fw += x[j] * f[jx + i - j];
        }
        q[i] = fw;
    }

    let mut jz = JK;
    let (mut n, ih, mut z);
    loop {
        // Distill q[] into iq[], in reverse.
        let mut zz = q[jz];
        let mut i = 0;
        let mut j = jz;
        while j > 0 {
            let fw = f64::from((TWON24 * zz) as i32);
            iq[i] = (zz - TWO24 * fw) as i32;
            zz = q[j - 1] + fw;
            i += 1;
            j -= 1;
        }

        // n.
        zz = scalbn(zz, q0);
        // Trim off the whole multiples of 8.
        zz -= 8.0 * (zz * 0.125).floor();
        let mut nn = zz as i32;
        zz -= f64::from(nn);
        let mut ihh = 0;
        if q0 > 0 {
            // iq[jz - 1] is needed to tell n.
            let i = iq[jz - 1] >> (24 - q0);
            nn += i;
            iq[jz - 1] -= i << (24 - q0);
            ihh = iq[jz - 1] >> (23 - q0);
        } else if q0 == 0 {
            ihh = iq[jz - 1] >> 23;
        } else if zz >= 0.5 {
            ihh = 2;
        }

        if ihh > 0 {
            // q > 0.5
            nn += 1;
            let mut carry = 0;
            for i in 0..jz {
                // 1 - q
                let j = iq[i];
                if carry == 0 {
                    if j != 0 {
                        carry = 1;
                        iq[i] = 0x100_0000 - j;
                    }
                } else {
                    iq[i] = 0xFF_FFFF - j;
                }
            }
            match q0 {
                // The rare case: one chance in 12.
                1 => iq[jz - 1] &= 0x7F_FFFF,
                2 => iq[jz - 1] &= 0x3F_FFFF,
                _ => {}
            }
            if ihh == 2 {
                zz = 1.0 - zz;
                if carry != 0 {
                    zz -= scalbn(1.0, q0);
                }
            }
        }

        // Whether more terms are needed.
        if zz == 0.0 {
            let mut j = 0;
            for i in (JK..jz).rev() {
                j |= iq[i];
            }
            if j == 0 {
                // k is the number of terms needed.
                let mut k = 1;
                while JK >= k && iq[JK - k] == 0 {
                    k += 1;
                }
                // Add q[jz + 1] up to q[jz + k].
                for i in jz + 1..=jz + k {
                    f[jx + i] = f64::from(TWO_OVER_PI[jv + i]);
                    let mut fw = 0.0;
                    for j in 0..=jx {
                        fw += x[j] * f[jx + i - j];
                    }
                    q[i] = fw;
                }
                jz += k;
                continue;
            }
        }
        (n, ih, z) = (nn, ihh, zz);
        break;
    }

    // Chop off the zero terms.
    if z == 0.0 {
        jz -= 1;
        q0 -= 24;
        while iq[jz] == 0 {
            jz -= 1;
            q0 -= 24;
        }
    } else {
        // Break z into 24-bit pieces if need be.
        z = scalbn(z, -q0);
        if z >= TWO24 {
            let fw = f64::from((TWON24 * z) as i32);
            iq[jz] = (z - TWO24 * fw) as i32;
            jz += 1;
            q0 += 24;
            iq[jz] = fw as i32;
        } else {
            iq[jz] = z as i32;
        }
    }

    // The integer pieces as floating-point values.
    let mut fw = scalbn(1.0, q0);
    for i in (0..=jz).rev() {
        q[i] = fw * f64::from(iq[i]);
        fw *= TWON24;
    }

    // PIO2[0..=jp] * q[jz..=0]
    for i in (0..=jz).rev() {
        let mut fw = 0.0;
        let mut k = 0;
        while k <= jp && k <= jz - i {
            fw += PIO2[k] * q[i + k];
            k += 1;
        }
        fq[jz - i] = fw;
    }

    // Compress fq[] into the result and its tail.
    let mut fw = 0.0;
    for i in (0..=jz).rev() {
        fw += fq[i];
    }
    let y0 = if ih == 0 { fw } else { -fw };
    fw = fq[0] - fw;
    for i in 1..=jz {
        fw += fq[i];
    }
    let y1 = if ih == 0 { fw } else { -fw };
    n &= 7;
    (n, [y0, y1])
}

/// x * 2^n, rounded once. The C calls the platform's `scalbn`, which is exact wherever the result is a normal
/// number, as every result here is; outside the range of one multiplication the steps are chosen so that only
/// the last one can round.
fn scalbn(x: f64, n: i32) -> f64 {
    const TWO1023: f64 = f64::from_bits(0x7FE0_0000_0000_0000); // 2^1023
    // 2^-1022 * 2^53: the 53 keeps a step that underflows from rounding before the last one does.
    const TWOM969: f64 = f64::from_bits(0x0360_0000_0000_0000); // 2^-969
    let (mut x, mut n) = (x, n);
    if n > 1023 {
        x *= TWO1023;
        n -= 1023;
        if n > 1023 {
            x *= TWO1023;
            n = (n - 1023).min(1023);
        }
    } else if n < -1022 {
        x *= TWOM969;
        n += 969;
        if n < -1022 {
            x *= TWOM969;
            n = (n + 969).max(-1022);
        }
    }
    x * f64::from_bits(((0x3FF + n) as u64) << 52)
}
