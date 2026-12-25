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
// This file holds the tests of the Rust translation of glibc's `s_sin.c`, `branred.c` and `sincostab.c`,
// as carried in V8 14.8's `third_party/glibc` (glibc revision
// 4e21c2075193e406a92c0d1cb091a7c804fda4d9); it was written in 2026.

//! Bit-exact expectations for `sin` and `cos`.
//!
//! The tables are Chrome 148.0.7778.216's own answers (Linux x86_64), taken from the table that
//! `tools/sg/oracle/math_table.mjs` records: the first of its inputs that fall in each range of the argument the C
//! tells apart, down to the quadrant a large argument reduces to. None of the expected bits came from this code.
//! The table has no zero and no infinity among its inputs, so those are checked separately against what the
//! language specification requires of them, which is exact.

use super::*;

const NAN: u64 = 0x7ff8_0000_0000_0000;

/// The bits of a result, every NaN as the one NaN the table writes.
fn bits(x: f64) -> u64 {
    if x.is_nan() {
        NAN
    } else {
        x.to_bits()
    }
}

fn check(name: &str, cases: &[(u64, u64)], f: fn(f64) -> f64) {
    assert!(cases.len() >= 24, "{name}: too few cases");
    for &(input, expected) in cases {
        let got = bits(f(f64::from_bits(input)));
        assert_eq!(got, expected, "{name}({input:016x}): expected {expected:016x}, got {got:016x}");
    }
}

#[test]
fn sin_has_chromes_bits() {
    check("sin", SIN, sin);
}

#[test]
fn cos_has_chromes_bits() {
    check("cos", COS, cos);
}

/// The cases reach every range of the argument that the C tells apart by its high word, with both signs in each,
/// and the NaN.
#[test]
fn the_cases_cover_every_range() {
    // Where each range ends: the subnormal numbers, the two limits of a tiny argument, 0.855469, 2.426265,
    // 105414350, and the finite numbers.
    const ENDS: [u32; 7] = [0x0010_0000, 0x3e40_0000, 0x3e50_0000, 0x3feb_6000, 0x4003_68fd, 0x4199_21fb, 0x7ff0_0000];
    for (name, cases) in [("sin", SIN), ("cos", COS)] {
        let mut start = 0;
        for end in ENDS {
            let within = |sign: u64| {
                cases.iter().any(|&(input, _)| {
                    let high = (input >> 32) as u32 & 0x7fff_ffff;
                    input >> 63 == sign && (start..end).contains(&high)
                })
            };
            // The table's one input from 2^-27 to 2^-26 is positive.
            assert!(within(0), "{name}: no positive case from {start:08x} to {end:08x}");
            assert!(within(1) || start == 0x3e40_0000, "{name}: no negative case from {start:08x} to {end:08x}");
            start = end;
        }
        assert!(cases.iter().any(|&(input, expected)| input == NAN && expected == NAN), "{name}: no NaN");
    }
}

/// What the language specification says outright for zeros, infinities and the NaN. These are not from the Chrome
/// table, which has no zero and no infinity among its inputs.
#[test]
fn special_values_are_the_specifications() {
    const INF: f64 = f64::INFINITY;
    let same = |name: &str, got: f64, expected: f64| {
        assert_eq!(bits(got), bits(expected), "{name}: expected {expected:?}, got {got:?}");
    };
    same("sin", sin(0.0), 0.0);
    same("sin", sin(-0.0), -0.0);
    same("sin", sin(INF), f64::NAN);
    same("sin", sin(-INF), f64::NAN);
    same("sin", sin(f64::NAN), f64::NAN);
    same("cos", cos(0.0), 1.0);
    same("cos", cos(-0.0), 1.0);
    same("cos", cos(INF), f64::NAN);
    same("cos", cos(-INF), f64::NAN);
    same("cos", cos(f64::NAN), f64::NAN);
}

const SIN: &[(u64, u64)] = &[
    // The NaN, and a subnormal number of each sign.
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x000c_abd6_69e4_f2c8),
    (0x800c_8798_8cc1_a87f, 0x800c_8798_8cc1_a87f),
    // Too small for anything but the first term: an ordinary number of each sign.
    (0x0183_a8b5_7bb9_8f3a, 0x0183_a8b5_7bb9_8f3a),
    (0xb55a_53b8_a8c5_ee39, 0xb55a_53b8_a8c5_ee39),
    // From 2^-27 to 2^-26, where the sine is still its argument and the cosine no longer the constant 1.
    (0x3e43_fbde_d282_baf0, 0x3e43_fbde_d282_baf0),
    // Below 0.855469: far under 0.126, just under it and over it, each sign.
    (0x3ee6_3ebe_c76d_a84c, 0x3ee6_3ebe_c76b_dda3),
    (0xbed1_1ec1_d5ba_a21d, 0xbed1_1ec1_d5ba_6dd8),
    (0x3fc0_1d70_4c00_0000, 0x3fc0_128c_89fa_fb51),
    (0xbfad_c0cd_3eb7_a8bd, 0xbfad_bc83_f99c_2410),
    (0x3fe0_f747_6d9b_635f, 0x3fe0_2ea3_c1ed_fce4),
    (0xbfc7_57b8_a19a_ddaf, 0xbfc7_36a7_6c55_71e0),
    // From 0.855469 to 2.426265, taken from pi/2: each side of pi/2 and each sign, near pi/2 and far from it.
    (0x3ff8_4157_2b7a_8aa0, 0x3fef_f3ae_cf52_de50),
    (0xbfee_8720_1400_0000, 0xbfea_1a7b_7b6d_b175),
    (0x3ffc_e621_d237_967d, 0x3fef_1e18_a585_771b),
    (0xbff9_b3fa_63c0_0000, 0xbfef_facb_f540_4407),
    (0x3fef_9521_5a05_e665, 0x3fea_b300_dfda_6c0e),
    (0x3ff9_be5e_ab44_5de2, 0x3fef_fa07_9bff_a07c),
    // From 2.426265 to 105414350, by the quick reduction: each quadrant, near its multiple of pi/2 and far from it.
    (0x4018_f112_ecb0_0000, 0xbfa8_71d2_8e13_a79f),
    (0xc0fe_5ab8_443c_a5f9, 0x3fc3_a8cb_9128_27b0),
    (0x401f_bceb_7950_0000, 0x3fef_e576_e245_6fd4),
    (0xc12d_bd30_cb6f_a4cb, 0x3fe9_563b_6f75_17d9),
    (0x4108_72ef_a6af_772a, 0x3f0c_cf18_3246_a3dd),
    (0xc09f_5cdc_6418_8d88, 0xbfd0_9b43_29e9_478e),
    (0x40c4_83eb_eb7e_4304, 0xbfef_ead3_a203_1ee3),
    (0xc18c_f248_21f1_7c77, 0xbfed_5631_cbf5_587f),
    (0x4158_be5b_034e_3b2e, 0x3fd4_8b0c_56a2_150c),
    // Past 105414350, by the long reduction: each quadrant and each sign, near a multiple of pi/2 and far from it.
    (0x7b73_ebb4_1e5f_1329, 0xbfaf_3a2e_95fb_3061),
    (0xf989_d237_e633_6d1f, 0x3fd1_85fa_27c6_7d1d),
    (0x69b6_be8b_4255_31dc, 0x3fef_fd11_d817_9f70),
    (0xe5bd_8265_c6a8_7e76, 0x3feb_e4b9_05b8_9abc),
    (0x7040_05c9_787c_62f8, 0xbfa8_fac2_cea7_fb36),
    (0xfb6a_9a74_f956_3be1, 0xbfd6_16c9_6b91_1390),
    (0x5a70_6eac_6431_a304, 0xbfef_fed0_2964_f160),
    (0xf918_a8b4_1a88_a9ee, 0xbfe9_ed91_07e6_f819),
    (0xc1db_a49b_8123_c71b, 0xbfe5_7e1c_6551_6190),
    (0xffe4_fa1a_3996_0d45, 0xbfec_8aa3_990b_fb37),
];
const COS: &[(u64, u64)] = &[
    // The NaN, and a subnormal number of each sign.
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x3ff0_0000_0000_0000),
    (0x800c_8798_8cc1_a87f, 0x3ff0_0000_0000_0000),
    // Too small for anything but the first term: an ordinary number of each sign.
    (0x0183_a8b5_7bb9_8f3a, 0x3ff0_0000_0000_0000),
    (0xb55a_53b8_a8c5_ee39, 0x3ff0_0000_0000_0000),
    // From 2^-27 to 2^-26, where the sine is still its argument and the cosine no longer the constant 1.
    (0x3e43_fbde_d282_baf0, 0x3ff0_0000_0000_0000),
    // Below 0.855469: far under 0.126, just under it and over it, each sign.
    (0x3ee6_3ebe_c76d_a84c, 0x3fef_ffff_fff8_449f),
    (0xbed1_1ec1_d5ba_a21d, 0x3fef_ffff_fffe_dae7),
    (0x3fc0_1d70_4c00_0000, 0x3fef_bf29_9609_c2bd),
    (0xbfad_c0cd_3eb7_a8bd, 0x3fef_f22c_003f_3b37),
    (0x3fe0_f747_6d9b_635f, 0x3feb_9b58_f4e5_2d30),
    (0xbfc7_57b8_a19a_ddaf, 0x3fef_7828_3abe_bdc0),
    // From 0.855469 to 2.426265, taken from pi/2: each side of pi/2 and each sign, near pi/2 and far from it.
    (0x3ff8_4157_2b7a_8aa0, 0x3fac_10ea_b156_f986),
    (0xbfee_8720_1400_0000, 0x3fe2_827d_9b0e_138d),
    (0x3ffc_e621_d237_967d, 0xbfcd_da2b_ead6_c331),
    (0xbff9_b3fa_63c0_0000, 0xbfa2_3ee4_b451_9736),
    (0x3fef_9521_5a05_e665, 0x3fe1_a3b4_7fab_3c35),
    (0x3ff9_be5e_ab44_5de2, 0xbfa3_8b33_a224_d443),
    // From 2.426265 to 105414350, by the quick reduction: each quadrant, near its multiple of pi/2 and far from it.
    (0x4018_f112_ecb0_0000, 0x3fef_f6a8_7a92_000e),
    (0xc0fe_5ab8_443c_a5f9, 0x3fef_9ecd_0069_85fe),
    (0x401f_bceb_7950_0000, 0xbfb4_96a1_3c72_d01a),
    (0xc12d_bd30_cb6f_a4cb, 0xbfe3_8bc3_a319_be73),
    (0x4108_72ef_a6af_772a, 0xbfef_ffff_ff30_82cb),
    (0xc09f_5cdc_6418_8d88, 0xbfee_e76b_5a59_c970),
    (0x40c4_83eb_eb7e_4304, 0xbfb2_64d5_e526_09a6),
    (0xc18c_f248_21f1_7c77, 0xbfd9_8ff4_e9bf_1cfd),
    (0x4158_be5b_034e_3b2e, 0xbfee_4e82_636a_b318),
    // Past 105414350, by the long reduction: each quadrant and each sign, near a multiple of pi/2 and far from it.
    (0x7b73_ebb4_1e5f_1329, 0x3fef_f0bf_cba1_2d8e),
    (0xf989_d237_e633_6d1f, 0x3fee_c6f3_69b5_5985),
    (0x69b6_be8b_4255_31dc, 0x3f9b_62f3_44c3_d57a),
    (0xe5bd_8265_c6a8_7e76, 0x3fdf_5dae_3cde_03f1),
    (0x7040_05c9_787c_62f8, 0xbfef_f63e_9ab3_dd8f),
    (0xfb6a_9a74_f956_3be1, 0xbfee_089b_f0db_a6f0),
    (0x5a70_6eac_6431_a304, 0xbf91_6e29_e617_e3d7),
    (0xf918_a8b4_1a88_a9ee, 0xbfe2_c134_9e07_20c8),
    (0xc1db_a49b_8123_c71b, 0x3fe7_b53c_b4f2_15d4),
    (0xffe4_fa1a_3996_0d45, 0xbfdc_f09d_2432_3693),
];

/// Arguments for which a platform's own library answers with other last bits than Chrome's (here the 21 of 50,000
/// recorded results, 25,000 for each function, where glibc 2.42 on Linux x86_64 differs): these fail if the functions
/// are the platform's.
const SIN_APART: &[(u64, u64)] = &[
    (0x43e1465f0c1870b8, 0x3fe64165c4bfa3c1),
    (0x41ee5a68d1fa7814, 0x3fea2901cff6a29a),
    (0x72bcc2838f16b24c, 0xbfe426299c432849),
    (0x464d5337579ecef7, 0x3fd034cb6e86b164),
    (0xbfc66b97d1000000, 0xbfc64e4a0257d6ea),
    (0x3fcb598812000000, 0x3fcb2460a055566b),
    (0xc032b912b3f00000, 0x3fc029d21277eb7f),
    (0x408cd62e2d3e0000, 0xbfe8292b1f6be96c),
    (0x403ef40e78c00000, 0xbfdc8f82416a4812),
    (0xc0827626d5260000, 0xbfc311f5ef81be0b),
    (0xc0848cd82d2c0000, 0x3feb24f16a9e3906),
];

const COS_APART: &[(u64, u64)] = &[
    (0xe07f42b3120167a9, 0xbfdfe8c60d632814),
    (0xd621794b68e408d4, 0xbfe708e60a58cae6),
    (0xfeae3ccf19d836a9, 0x3fde352d82e5e51b),
    (0x3fd3648fb7800000, 0x3fee8ac990e41f40),
    (0xbfd6a43699800000, 0x3fee04b04ece313d),
    (0x4001ec959ae00000, 0xbfe3dd5746df7f95),
    (0xc020274720200000, 0xbfcc465072f72f9b),
    (0x3fffad3f53000000, 0xbfd973cab0458677),
    (0x3ff0c78955800000, 0x3fdfea75ce281bfc),
    (0x4082e4d6155e0000, 0x3fc3634aa4caa587),
];

#[test]
fn sin_and_cos_have_chromes_bits_where_a_platform_library_has_others() {
    for (name, cases, f) in [("sin", SIN_APART, sin as fn(f64) -> f64), ("cos", COS_APART, cos)] {
        for &(input, expected) in cases {
            let got = bits(f(f64::from_bits(input)));
            assert_eq!(got, expected, "{name}({input:016x}): expected {expected:016x}, got {got:016x}");
        }
    }
}
