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

#[cfg(test)]
mod tests;

/// Not yet the routine: the platform's.
pub(crate) fn sin(x: f64) -> f64 {
    x.sin()
}

/// Not yet the routine: the platform's.
pub(crate) fn cos(x: f64) -> f64 {
    x.cos()
}
