// SPDX-License-Identifier: LGPL-2.1-or-later
//
// IBM Accurate Mathematical Library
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
// You should have received a copy of the GNU Lesser General Public License
// along with this program; if not, see <https://www.gnu.org/licenses/>.
//
// This file is a Rust translation of glibc's `mydefs.h`, with the word order of `endian.h`,
// as carried in V8 14.8's `third_party/glibc` (glibc revision
// 4e21c2075193e406a92c0d1cb091a7c804fda4d9); it was modified (translated to Rust) in 2026.

//! `sin` and `cos`, computed the way Chrome computes them, so that every result has the same bits as Chrome's on
//! every platform.
//!
//! V8 takes these two from glibc and not from fdlibm: a table of the sine and cosine of every 128th up to pi/4,
//! with a short polynomial for what is left over, and for an argument past 105414350 a reduction against 2/pi in
//! 24-bit pieces. Each function keeps the constants and the order of operations of the C it follows: no step is
//! rearranged and nothing is fused.
//!
//! The C reads a double through a union of two 32-bit integers. The helpers here do the same on the bits, the more
//! significant half being the second integer of the pair on a little-endian machine, which is the layout the
//! constants and the table are taken from.

mod branred;
mod s_sin;
mod sincostab;
#[cfg(test)]
mod tests;

pub(crate) use s_sin::{cos, sin};

/// The more significant 32 bits of a double, signed as the C's `int4` is.
fn high(x: f64) -> i32 {
    (x.to_bits() >> 32) as i32
}

/// The less significant 32 bits of a double, signed as the C's `int4` is.
fn low(x: f64) -> i32 {
    x.to_bits() as i32
}

/// `x` with its more significant 32 bits replaced.
fn with_high(x: f64, high: i32) -> f64 {
    f64::from_bits(u64::from(high as u32) << 32 | u64::from(x.to_bits() as u32))
}
