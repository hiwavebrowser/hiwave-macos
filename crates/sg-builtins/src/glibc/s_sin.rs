// SPDX-License-Identifier: LGPL-2.1-or-later
//
// IBM Accurate Mathematical Library
// written by International Business Machines Corp.
// Copyright (C) 2001-2022 Free Software Foundation, Inc.
//
// This program is free software; you can redistribute it and/or modify
// it under the terms of the GNU Lesser General Public License as published by
// the Free Software Foundation; either version 2.1 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU Lesser General Public License for more details.
//
// You should have received a copy of the GNU  Lesser General Public License
// along with this program; if not, see <https://www.gnu.org/licenses/>.
//
// This file is a Rust translation of glibc's `s_sin.c` and `usncs.h`,
// as carried in V8 14.8's `third_party/glibc` (glibc revision
// 4e21c2075193e406a92c0d1cb091a7c804fda4d9); it was modified (translated to Rust) in 2026.

//! `sin` and `cos`: the routines the C calls `usin` and `ucos`, good to about 0.55 of a unit in the last place.
//!
//! The arithmetic assumes rounding to nearest, which is the only rounding Rust's floating-point operations have.
//! The copy of the C that V8 carries sets neither a rounding mode nor `errno`, and nothing here does either: a
//! guard such as `SET_RESTORE_ROUND`, which holds the rounding at nearest for the length of a routine, changes
//! nothing where the rounding is never anything else, and there is no `errno` to set.

use super::branred::branred;
use super::sincostab::SINCOSTAB;
use super::{high, low};

// From usncs.h. Its `aa`, `bb` and `mp3` are used by neither function and are left out.
const S1: f64 = f64::from_bits(0xBFC5_5555_5555_5555); // -0x1.5555555555555p-3 (-0.16666666666666666)
const S2: f64 = f64::from_bits(0x3F81_1111_1111_0ECE); // 0x1.1111111110ECEp-7 (0.0083333333333323288)
const S3: f64 = f64::from_bits(0xBF2A_01A0_19DB_08B8); // -0x1.A01A019DB08B8p-13 (-0.00019841269834414642)
const S4: f64 = f64::from_bits(0x3EC7_1DE2_7B9A_7ED9); // 0x1.71DE27B9A7ED9p-19 (2.755729806860771e-06)
const S5: f64 = f64::from_bits(0xBE5A_DDFF_C2FC_DF59); // -0x1.ADDFFC2FCDF59p-26 (-2.5022014848318398e-08)
/// Added to a number below 1, it leaves that number rounded to a whole count of 128ths in its low word.
const BIG: f64 = f64::from_bits(0x42C8_0000_0000_0000); // 0x1.8000000000000p45 (52776558133248)
/// pi/2, and what the first number misses of it.
const HP0: f64 = f64::from_bits(0x3FF9_21FB_5444_2D18); // 0x1.921FB54442D18p0 (1.5707963267948966)
const HP1: f64 = f64::from_bits(0x3C91_A626_3314_5C07); // 0x1.1A62633145C07p-54 (6.123233995736766e-17)
/// pi/2 in four pieces, the largest first.
const MP1: f64 = f64::from_bits(0x3FF9_21FB_5800_0000); // 0x1.921FB58000000p0 (1.5707963407039642)
const MP2: f64 = f64::from_bits(0xBE4D_DE97_3C00_0000); // -0x1.DDE973C000000p-27 (-1.3909067564377153e-08)
const PP3: f64 = f64::from_bits(0xBC8C_B3B3_9800_0000); // -0x1.CB3B398000000p-55 (-4.9789962314799099e-17)
const PP4: f64 = f64::from_bits(0xBACD_747F_23E3_2ED7); // -0x1.d747f23e32ed7p-83 (-1.9034889620193266e-25)
/// 2/pi.
const HPINV: f64 = f64::from_bits(0x3FE4_5F30_6DC9_C883); // 0x1.45F306DC9C883p-1 (0.63661977236758138)
/// Added to a number and taken away again, it rounds that number to a whole one.
const TOINT: f64 = f64::from_bits(0x4338_0000_0000_0000); // 0x1.8000000000000p52 (6755399441055744)

// From s_sin.c: the polynomials for the sine and cosine of what the table leaves over.
const SN3: f64 = f64::from_bits(0xBFC5_5555_5555_5515); // -1.66666666666664880952546298448555E-01
const SN5: f64 = f64::from_bits(0x3F81_1110_E829_872F); // 8.33333214285722277379541354343671E-03
const CS2: f64 = f64::from_bits(0x3FE0_0000_0000_0000); // 4.99999999999999999999950396842453E-01
const CS4: f64 = f64::from_bits(0xBFA5_5555_5555_5535); // -4.16666666666664434524222570944589E-02
const CS6: f64 = f64::from_bits(0x3F56_C16B_EDD9_E239); // 1.38888874007937613028114285595617E-03

/// Below this the sine is a polynomial alone, without the table.
const TAYLOR_LIMIT: f64 = f64::from_bits(0x3FC0_20C4_9BA5_E354); // 0.126

/// The C's `POLYNOMIAL2`.
fn polynomial2(xx: f64) -> f64 {
    (((S5 * xx + S4) * xx + S3) * xx + S2) * xx
}

/// The C's `POLYNOMIAL`.
fn polynomial(xx: f64) -> f64 {
    polynomial2(xx) + S1
}

/// The C's `TAYLOR_SIN`: the series of the sine, x - x^3/3! + x^5/5! - x^7/7! + x^9/9!, with the tail `dx` of the
/// argument brought in as dx - dx*x^2/2. `S1` to `S5` are those reciprocals of factorials, nearly.
fn taylor_sin(xx: f64, x: f64, dx: f64) -> f64 {
    let t = (polynomial(xx) * x - 0.5 * dx) * xx + dx;
    x + t
}

/// The C's `SINCOS_TABLE_LOOKUP`: the sine, its tail, the cosine and its tail for the count of 128ths in the low
/// word of `u`.
fn sincos_table_lookup(u: f64) -> (f64, f64, f64, f64) {
    let k = (low(u) << 2) as usize;
    (
        f64::from_bits(SINCOSTAB[k]),
        f64::from_bits(SINCOSTAB[k + 1]),
        f64::from_bits(SINCOSTAB[k + 2]),
        f64::from_bits(SINCOSTAB[k + 3]),
    )
}

/// The cosine of a number given as `x` and its tail `dx`: the table's sine and cosine of the nearest 128th, put
/// together with the polynomials' sine and cosine of what is left.
fn do_cos(x: f64, dx: f64) -> f64 {
    let (mut x, mut dx) = (x, dx);
    if x < 0.0 {
        dx = -dx;
    }

    let u = BIG + x.abs();
    x = x.abs() - (u - BIG) + dx;

    let xx = x * x;
    let s = x + x * xx * (SN3 + xx * SN5);
    let c = xx * (CS2 + xx * (CS4 + xx * CS6));
    let (sn, ssn, cs, ccs) = sincos_table_lookup(u);
    let cor = (ccs - s * ssn - cs * c) - sn * s;
    cs + cor
}

/// The sine of a number given as `x` and its tail `dx`, the same way; below 0.126 by the series alone.
fn do_sin(x: f64, dx: f64) -> f64 {
    let xold = x;
    let (mut x, mut dx) = (x, dx);
    // The error is at most 0.501 of a unit in the last place below 0.126, and 0.518 otherwise.
    if x.abs() < TAYLOR_LIMIT {
        return taylor_sin(x * x, x, dx);
    }

    if x <= 0.0 {
        dx = -dx;
    }
    let u = BIG + x.abs();
    x = x.abs() - (u - BIG);

    let xx = x * x;
    let s = x + (dx + x * xx * (SN3 + xx * SN5));
    let c = x * dx + xx * (CS2 + xx * (CS4 + xx * CS6));
    let (sn, ssn, cs, ccs) = sincos_table_lookup(u);
    let cor = (ssn + s * ccs - sn * c) + cs * s;
    (sn + cor).copysign(xold)
}

/// `x`, of a size below 105414350, less the nearest multiple of pi/2: that multiple's last two bits, and the rest as
/// a number and its tail. The reduction is good to 136 bits, so that when `x` is large and the result close to
/// zero, all 53 bits of the result are right.
fn reduce_sincos(x: f64) -> (i32, f64, f64) {
    let t = x * HPINV + TOINT;
    let xn = t - TOINT;
    let v = t;
    let y = (x - xn * MP1) - xn * MP2;
    let n = low(v) & 3;

    let mut t1 = xn * PP3;
    let t2 = y - t1;
    let mut db = (y - t2) - t1;

    t1 = xn * PP4;
    let b = t2 - t1;
    db += (t2 - b) - t1;

    (n, b, db)
}

/// The sine or cosine of `a` and its tail `da`, as the quadrant `n` asks.
fn do_sincos(a: f64, da: f64, n: i32) -> f64 {
    let retval = if n & 1 != 0 {
        // At most 0.513 of a unit in the last place.
        do_cos(a, da)
    } else {
        // At most 0.501 where the square is below 0.01588, and 0.518 otherwise.
        do_sin(a, da)
    };

    if n & 2 != 0 {
        -retval
    } else {
        retval
    }
}

/// The C's `glibc_sin`.
pub(crate) fn sin(x: f64) -> f64 {
    let m = high(x);
    // Without the sign.
    let k = 0x7fff_ffff & m;
    if k < 0x3e50_0000 {
        // Below 2^-26 the sine is the number itself: a zero keeps its sign.
        x
    } else if k < 0x3feb_6000 {
        // 2^-26 < |x| < 0.855469. At most 0.548 of a unit in the last place.
        do_sin(x, 0.0)
    } else if k < 0x4003_68fd {
        // 0.855469 < |x| < 2.426265. At most 0.51.
        let t = HP0 - x.abs();
        do_cos(t, HP1).copysign(x)
    } else if k < 0x4199_21FB {
        // 2.426265 < |x| < 105414350.
        let (n, a, da) = reduce_sincos(x);
        do_sincos(a, da, n)
    } else if k < 0x7ff0_0000 {
        // 105414350 < |x| < 2^1024.
        let (n, a, da) = branred(x);
        do_sincos(a, da, n)
    } else {
        // An infinity or a NaN: a NaN.
        #[allow(clippy::eq_op)]
        let nan = x / x;
        nan
    }
}

/// The C's `glibc_cos`.
pub(crate) fn cos(x: f64) -> f64 {
    let m = high(x);
    let k = 0x7fff_ffff & m;

    if k < 0x3e40_0000 {
        // Below 2^-27 the cosine is 1.
        1.0
    } else if k < 0x3feb_6000 {
        // 2^-27 < |x| < 0.855469. At most 0.51 of a unit in the last place.
        do_cos(x, 0.0)
    } else if k < 0x4003_68fd {
        // 0.855469 < |x| < 2.426265.
        let y = HP0 - x.abs();
        let a = y + HP1;
        let da = (y - a) + HP1;
        // At most 0.501 where the square is below 0.01588, and 0.518 otherwise. The reduction has 106 bits here,
        // which is enough.
        do_sin(a, da)
    } else if k < 0x4199_21FB {
        // 2.426265 < |x| < 105414350.
        let (n, a, da) = reduce_sincos(x);
        do_sincos(a, da, n.wrapping_add(1))
    } else if k < 0x7ff0_0000 {
        // 105414350 < |x| < 2^1024.
        let (n, a, da) = branred(x);
        do_sincos(a, da, n.wrapping_add(1))
    } else {
        // An infinity or a NaN: a NaN.
        #[allow(clippy::eq_op)]
        let nan = x / x;
        nan
    }
}
