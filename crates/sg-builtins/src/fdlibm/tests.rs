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

//! Bit-exact expectations for every function here.
//!
//! The tables are Chrome 148.0.7778.216's own answers (Linux x86_64), taken from the table that
//! `tools/sg/oracle/math_table.mjs` records: for each function the NaN, both subnormal numbers, a huge number of
//! each sign and a tiny one from its inputs of any bits, then six inputs from its ranges whose results are ordinary
//! numbers. None of the expected bits came from this code. The table has no zero and no infinity among its inputs,
//! so those are checked separately against what the language specification requires of them, which is exact.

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

/// A function of one number.
type Unary = fn(f64) -> f64;

fn check(name: &str, cases: &[(u64, u64)], f: Unary) {
    assert!(cases.len() >= 8, "{name}: too few cases");
    for &(input, expected) in cases {
        let got = bits(f(f64::from_bits(input)));
        assert_eq!(got, expected, "{name}({input:016x}): expected {expected:016x}, got {got:016x}");
    }
}

#[test]
fn one_argument_functions_have_chromes_bits() {
    check("acos", ACOS, acos);
    check("acosh", ACOSH, acosh);
    check("asin", ASIN, asin);
    check("asinh", ASINH, asinh);
    check("atan", ATAN, atan);
    check("atanh", ATANH, atanh);
    check("cbrt", CBRT, cbrt);
    check("cosh", COSH, cosh);
    check("exp", EXP, exp);
    check("expm1", EXPM1, expm1);
    check("log", LOG, log);
    check("log10", LOG10, log10);
    check("log1p", LOG1P, log1p);
    check("log2", LOG2, log2);
    check("sinh", SINH, sinh);
    check("tan", TAN, tan);
}

#[test]
fn atan2_has_chromes_bits() {
    for &(y, x, expected) in ATAN2 {
        let got = bits(atan2(f64::from_bits(y), f64::from_bits(x)));
        assert_eq!(got, expected, "atan2({y:016x}, {x:016x}): expected {expected:016x}, got {got:016x}");
    }
}

#[test]
fn hypot_has_chromes_bits() {
    for &(a, b, expected) in HYPOT {
        let got = bits(hypot(&[f64::from_bits(a), f64::from_bits(b)]));
        assert_eq!(got, expected, "hypot({a:016x}, {b:016x}): expected {expected:016x}, got {got:016x}");
    }
    for &(a, b, c, expected) in HYPOT3 {
        let got = bits(hypot(&[f64::from_bits(a), f64::from_bits(b), f64::from_bits(c)]));
        assert_eq!(got, expected, "hypot({a:016x}, {b:016x}, {c:016x}): expected {expected:016x}");
    }
}

/// `tan` of a number past 2^19 * pi/2 takes the reduction by the long table of 2/pi: the table's two huge inputs.
#[test]
fn tan_of_a_huge_number_is_reduced_exactly() {
    for &(input, expected) in &TAN[3..5] {
        assert!(f64::from_bits(input).abs() > 1e100);
        assert_ne!(expected, NAN);
        assert_eq!(bits(tan(f64::from_bits(input))), expected);
    }
}

/// What the language specification says outright for zeros, infinities and arguments outside a function's domain.
/// These are not from the Chrome table, which has no such inputs.
#[test]
fn special_values_are_the_specifications() {
    const INF: f64 = f64::INFINITY;
    let same = |name: &str, got: f64, expected: f64| {
        assert_eq!(bits(got), bits(expected), "{name}: expected {expected:?}, got {got:?}");
    };
    // The functions that give back a zero of either sign, and their own argument at an infinity.
    let odd: [(&str, Unary); 8] = [
        ("asin", asin),
        ("asinh", asinh),
        ("atan", atan),
        ("atanh", atanh),
        ("cbrt", cbrt),
        ("expm1", expm1),
        ("sinh", sinh),
        ("tan", tan),
    ];
    for (name, f) in odd {
        same(name, f(0.0), 0.0);
        same(name, f(-0.0), -0.0);
        same(name, f(f64::NAN), f64::NAN);
    }
    same("log1p", log1p(0.0), 0.0);
    same("log1p", log1p(-0.0), -0.0);
    for (name, f) in [("asinh", asinh as Unary), ("cbrt", cbrt), ("sinh", sinh)] {
        same(name, f(INF), INF);
        same(name, f(-INF), -INF);
    }
    same("acos", acos(1.0), 0.0);
    same("acos", acos(1.5), f64::NAN);
    same("acos", acos(-1.5), f64::NAN);
    same("acosh", acosh(1.0), 0.0);
    same("acosh", acosh(0.5), f64::NAN);
    same("acosh", acosh(INF), INF);
    same("asin", asin(1.5), f64::NAN);
    same("atanh", atanh(1.0), INF);
    same("atanh", atanh(-1.0), -INF);
    same("atanh", atanh(1.5), f64::NAN);
    same("cosh", cosh(0.0), 1.0);
    same("cosh", cosh(-0.0), 1.0);
    same("cosh", cosh(INF), INF);
    same("cosh", cosh(-INF), INF);
    same("exp", exp(0.0), 1.0);
    same("exp", exp(-0.0), 1.0);
    same("exp", exp(INF), INF);
    same("exp", exp(-INF), 0.0);
    same("expm1", expm1(INF), INF);
    same("expm1", expm1(-INF), -1.0);
    for (name, f) in [("log", log as Unary), ("log10", log10), ("log2", log2)] {
        same(name, f(1.0), 0.0);
        same(name, f(0.0), -INF);
        same(name, f(-0.0), -INF);
        same(name, f(-1.0), f64::NAN);
        same(name, f(INF), INF);
        same(name, f(f64::NAN), f64::NAN);
    }
    same("log1p", log1p(-1.0), -INF);
    same("log1p", log1p(-1.5), f64::NAN);
    same("log1p", log1p(INF), INF);
    same("tan", tan(INF), f64::NAN);
    same("tan", tan(-INF), f64::NAN);
    same("atan2", atan2(0.0, 1.0), 0.0);
    same("atan2", atan2(-0.0, 1.0), -0.0);
    same("atan2", atan2(0.0, 0.0), 0.0);
    same("atan2", atan2(-0.0, 0.0), -0.0);
    same("atan2", atan2(1.0, INF), 0.0);
    same("atan2", atan2(-1.0, INF), -0.0);
    same("atan2", atan2(f64::NAN, 1.0), f64::NAN);
    same("atan2", atan2(1.0, f64::NAN), f64::NAN);
    same("hypot", hypot(&[]), 0.0);
    same("hypot", hypot(&[-0.0]), 0.0);
    same("hypot", hypot(&[-0.0, 0.0]), 0.0);
    same("hypot", hypot(&[f64::NAN, -INF]), INF);
    same("hypot", hypot(&[f64::NAN, 1.0]), f64::NAN);
    same("hypot", hypot(&[f64::NAN, 1.0, INF]), INF);
    same("hypot", hypot(&[1.0, f64::NAN, 1.0, 1.0]), f64::NAN);
    same("hypot", hypot(&[1.0, f64::NAN, 1.0, -INF]), INF);
    same("hypot", hypot(&[0.0, 0.0, 0.0, -0.0]), 0.0);
}

const ACOS: &[(u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x3ff9_21fb_5444_2d18),
    (0x800c_8798_8cc1_a87f, 0x3ff9_21fb_5444_2d18),
    (0x761d_c0de_0e78_ea8a, 0x7ff8_0000_0000_0000),
    (0xe02e_553e_510c_4619, 0x7ff8_0000_0000_0000),
    (0x0183_a8b5_7bb9_8f3a, 0x3ff9_21fb_5444_2d18),
    (0x3fed_1671_8280_0000, 0x3fdb_842e_01e0_2350),
    (0xbfd0_3d8b_bd00_0000, 0x3ffd_3cdb_f1c0_aa40),
    (0xbfee_b1e9_1b80_0000, 0x4006_d713_6be1_6c5c),
    (0x3fdc_8aca_cf00_0000, 0x3ff1_bc91_93df_0982),
    (0xbfc1_4e1d_6000_0000, 0x3ffb_4d72_73fd_32f2),
    (0xbf4f_94ef_d126_e979, 0x3ff9_25ed_f248_92f5),
];
const ACOSH: &[(u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x7ff8_0000_0000_0000),
    (0x800c_8798_8cc1_a87f, 0x7ff8_0000_0000_0000),
    (0x761d_c0de_0e78_ea8a, 0x4082_cca1_b5b2_8c51),
    (0xe02e_553e_510c_4619, 0x7ff8_0000_0000_0000),
    (0x0183_a8b5_7bb9_8f3a, 0x7ff8_0000_0000_0000),
    (0x3fed_1671_8280_0000, 0x7ff8_0000_0000_0000),
    (0x400d_7f23_61c0_0000, 0x3fff_aa3d_f7d9_9354),
    (0x401f_bceb_7950_0000, 0x4006_153d_b8ec_bd72),
    (0x4079_27c1_88a2_0000, 0x401a_c361_d219_4441),
    (0xbf4f_94ef_d126_e979, 0x7ff8_0000_0000_0000),
];
const ASIN: &[(u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x000c_abd6_69e4_f2c8),
    (0x800c_8798_8cc1_a87f, 0x800c_8798_8cc1_a87f),
    (0x761d_c0de_0e78_ea8a, 0x7ff8_0000_0000_0000),
    (0xe02e_553e_510c_4619, 0x7ff8_0000_0000_0000),
    (0x0183_a8b5_7bb9_8f3a, 0x0183_a8b5_7bb9_8f3a),
    (0x3fed_1671_8280_0000, 0x3ff2_40ef_d3cc_2444),
    (0xbfd0_3d8b_bd00_0000, 0xbfd0_6b82_75f1_f4a1),
    (0xbfee_b1e9_1b80_0000, 0xbff4_8c2b_837e_ab9f),
    (0x3fdc_8aca_cf00_0000, 0x3fdd_95a7_0194_8e5c),
    (0xbfc1_4e1d_6000_0000, 0xbfc1_5bb8_fdc8_2ecf),
    (0xbf4f_94ef_d126_e979, 0xbf4f_94f0_232e_e4bd),
];
const ASINH: &[(u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x000c_abd6_69e4_f2c8),
    (0x800c_8798_8cc1_a87f, 0x800c_8798_8cc1_a87f),
    (0x761d_c0de_0e78_ea8a, 0x4082_cca1_b5b2_8c51),
    (0xe02e_553e_510c_4619, 0xc076_64db_8360_18fd),
    (0x0183_a8b5_7bb9_8f3a, 0x0183_a8b5_7bb9_8f3a),
    (0x3fed_1671_8280_0000, 0x3fea_18da_bcc0_87d2),
    (0xbfd0_3d8b_bd00_0000, 0xbfd0_122c_1911_5ae0),
    (0xbfee_b1e9_1b80_0000, 0xbfeb_458d_0410_d3ce),
    (0xc010_ef7d_1720_0000, 0xc001_330d_a91c_4f10),
    (0xc048_e59a_26a0_0000, 0xc012_6790_ab58_580d),
    (0xbf4f_94ef_d126_e979, 0xbf4f_94ef_7f1e_f2b3),
];
const ATAN: &[(u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x000c_abd6_69e4_f2c8),
    (0x800c_8798_8cc1_a87f, 0x800c_8798_8cc1_a87f),
    (0x761d_c0de_0e78_ea8a, 0x3ff9_21fb_5444_2d18),
    (0xe02e_553e_510c_4619, 0xbff9_21fb_5444_2d18),
    (0x0183_a8b5_7bb9_8f3a, 0x0183_a8b5_7bb9_8f3a),
    (0x3fed_1671_8280_0000, 0x3fe7_9bba_14f3_c6a1),
    (0xbfd0_3d8b_bd00_0000, 0xbfcf_cf35_850e_5297),
    (0xbfee_b1e9_1b80_0000, 0xbfe8_777c_0975_23ea),
    (0xc010_ef7d_1720_0000, 0xbff5_6bf5_0b34_8caa),
    (0xc048_e59a_26a0_0000, 0xbff8_cfbb_c7e5_0d9c),
    (0xbf4f_94ef_d126_e979, 0xbf4f_94ef_2d16_fd6e),
];
const ATANH: &[(u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x000c_abd6_69e4_f2c8),
    (0x800c_8798_8cc1_a87f, 0x800c_8798_8cc1_a87f),
    (0x761d_c0de_0e78_ea8a, 0x7ff8_0000_0000_0000),
    (0xe02e_553e_510c_4619, 0x7ff8_0000_0000_0000),
    (0x0183_a8b5_7bb9_8f3a, 0x0183_a8b5_7bb9_8f3a),
    (0x3fed_1671_8280_0000, 0x3ff8_58cb_40e5_6f5c),
    (0xbfd0_3d8b_bd00_0000, 0xbfd0_9a66_0aa2_0f7e),
    (0xbfee_b1e9_1b80_0000, 0xbffe_f9f5_474c_560a),
    (0x3fdc_8aca_cf00_0000, 0x3fde_b2bf_7e4e_0e10),
    (0xbfc1_4e1d_6000_0000, 0xbfc1_6967_ee03_9c49),
    (0xbf4f_94ef_d126_e979, 0xbf4f_94f0_7536_e181),
];
const CBRT: &[(u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x2aa2_a697_bb1f_c9f3),
    (0x800c_8798_8cc1_a87f, 0xaaa2_94be_a78e_6f85),
    (0x761d_c0de_0e78_ea8a, 0x51ff_3b9e_7a5b_b464),
    (0xe02e_553e_510c_4619, 0xcaaf_6f34_1c7e_693d),
    (0x0183_a8b5_7bb9_8f3a, 0x2b21_2310_35c2_fc9a),
    (0x3fed_1671_8280_0000, 0x3fee_ff89_2fdb_c16b),
    (0xbfd0_3d8b_bd00_0000, 0xbfe4_425b_1a29_5856),
    (0xbfee_b1e9_1b80_0000, 0xbfef_8f16_7449_d546),
    (0xc010_ef7d_1720_0000, 0xbff9_e252_dcd0_0c9f),
    (0xc048_e59a_26a0_0000, 0xc00d_6e82_427e_406e),
    (0xbf4f_94ef_d126_e979, 0xbfb9_498b_872c_7bce),
];
const COSH: &[(u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x3ff0_0000_0000_0000),
    (0x800c_8798_8cc1_a87f, 0x3ff0_0000_0000_0000),
    (0x761d_c0de_0e78_ea8a, 0x7ff0_0000_0000_0000),
    (0xe02e_553e_510c_4619, 0x7ff0_0000_0000_0000),
    (0x0183_a8b5_7bb9_8f3a, 0x3ff0_0000_0000_0000),
    (0x3fed_1671_8280_0000, 0x3ff7_13f5_26b2_2c32),
    (0xbfd0_3d8b_bd00_0000, 0x3ff0_8495_add1_e0e1),
    (0xbfee_b1e9_1b80_0000, 0x3ff7_f159_7bf9_5466),
    (0xc010_ef7d_1720_0000, 0x4041_3fe8_84ee_f009),
    (0xc048_e59a_26a0_0000, 0x445c_95ee_c9f1_ad99),
    (0xbf4f_94ef_d126_e979, 0x3ff0_0000_7cad_17fc),
];
const EXP: &[(u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x3ff0_0000_0000_0000),
    (0x800c_8798_8cc1_a87f, 0x3ff0_0000_0000_0000),
    (0x761d_c0de_0e78_ea8a, 0x7ff0_0000_0000_0000),
    (0xe02e_553e_510c_4619, 0x0000_0000_0000_0000),
    (0x0183_a8b5_7bb9_8f3a, 0x3ff0_0000_0000_0000),
    (0x3fed_1671_8280_0000, 0x4003_dac1_3476_2f22),
    (0xbfd0_3d8b_bd00_0000, 0x3fe8_d403_d696_bece),
    (0xbfee_b1e9_1b80_0000, 0x3fd8_863a_2a73_21bf),
    (0xc010_ef7d_1720_0000, 0x3f8d_b021_a155_b8a1),
    (0xc048_e59a_26a0_0000, 0x3b71_e93b_d43e_46cf),
    (0xbf4f_94ef_d126_e979, 0x3fef_f81b_bd51_6440),
];
const EXPM1: &[(u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x000c_abd6_69e4_f2c8),
    (0x800c_8798_8cc1_a87f, 0x800c_8798_8cc1_a87f),
    (0x761d_c0de_0e78_ea8a, 0x7ff0_0000_0000_0000),
    (0xe02e_553e_510c_4619, 0xbff0_0000_0000_0000),
    (0x0183_a8b5_7bb9_8f3a, 0x0183_a8b5_7bb9_8f3a),
    (0x3fed_1671_8280_0000, 0x3ff7_b582_68ec_5e43),
    (0xbfd0_3d8b_bd00_0000, 0xbfcc_aff0_a5a5_04c8),
    (0xbfee_b1e9_1b80_0000, 0xbfe3_bce2_eac6_6f20),
    (0xc010_ef7d_1720_0000, 0xbfef_893f_797a_a91d),
    (0xc048_e59a_26a0_0000, 0xbff0_0000_0000_0000),
    (0xbf4f_94ef_d126_e979, 0xbf4f_910a_ba6f_017c),
];
const LOG: &[(u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0xc086_2509_91a9_af0a),
    (0x800c_8798_8cc1_a87f, 0x7ff8_0000_0000_0000),
    (0x761d_c0de_0e78_ea8a, 0x4082_c716_24f2_cdc3),
    (0xe02e_553e_510c_4619, 0x7ff8_0000_0000_0000),
    (0x0183_a8b5_7bb9_8f3a, 0xc085_a1fc_1472_8dc7),
    (0x3fed_1671_8280_0000, 0xbfb8_6d8b_e444_c17a),
    (0x3fc0_1d70_4c00_0000, 0xc000_9407_9340_47d9),
    (0x400d_7f23_61c0_0000, 0x3ff4_e09a_3f23_4ddb),
    (0x401f_bceb_7950_0000, 0x4000_91db_7118_3b1b),
    (0x4079_27c1_88a2_0000, 0x4017_fd99_d9cb_2e08),
    (0x3f41_e204_56c8_b439, 0xc01e_0daf_4781_b3a8),
];
const LOG10: &[(u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0xc073_3c10_349b_38c9),
    (0x800c_8798_8cc1_a87f, 0x7ff8_0000_0000_0000),
    (0x761d_c0de_0e78_ea8a, 0x4070_4f61_dd4d_d946),
    (0xe02e_553e_510c_4619, 0x7ff8_0000_0000_0000),
    (0x0183_a8b5_7bb9_8f3a, 0xc072_ca3b_7d4f_e58d),
    (0x3fed_1671_8280_0000, 0xbfa5_37c2_ed41_6191),
    (0x3fc0_1d70_4c00_0000, 0xbfec_cca2_707d_8ba4),
    (0x400d_7f23_61c0_0000, 0x3fe2_2243_44e3_f9b7),
    (0x401f_bceb_7950_0000, 0x3fec_c8dc_5632_743a),
    (0x4079_27c1_88a2_0000, 0x4004_d686_de64_02bf),
    (0x3f41_e204_56c8_b439, 0xc00a_1aa6_4cba_4ba2),
];
const LOG1P: &[(u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x000c_abd6_69e4_f2c8),
    (0x800c_8798_8cc1_a87f, 0x800c_8798_8cc1_a87f),
    (0x761d_c0de_0e78_ea8a, 0x4082_c716_24f2_cdc3),
    (0xe02e_553e_510c_4619, 0x7ff8_0000_0000_0000),
    (0x0183_a8b5_7bb9_8f3a, 0x0183_a8b5_7bb9_8f3a),
    (0x3fed_1671_8280_0000, 0x3fe4_b0bc_3d74_6d27),
    (0xbfd0_3d8b_bd00_0000, 0xbfd2_bba6_8112_f209),
    (0xbfee_b1e9_1b80_0000, 0xc009_9895_e547_8d39),
    (0x400d_7f23_61c0_0000, 0x3ff8_b78a_4a1b_c476),
    (0x4079_27c1_88a2_0000, 0x4018_0024_5b6a_b0fe),
    (0xbf4f_94ef_d126_e979, 0xbf4f_98d5_de10_0f7d),
];
const LOG2: &[(u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0xc08f_f2b1_2e53_95f2),
    (0x800c_8798_8cc1_a87f, 0x7ff8_0000_0000_0000),
    (0x761d_c0de_0e78_ea8a, 0x408b_1728_ec5b_96fc),
    (0xe02e_553e_510c_4619, 0x7ff8_0000_0000_0000),
    (0x0183_a8b5_7bb9_8f3a, 0xc08f_359f_7fd7_7897),
    (0x3fed_1671_8280_0000, 0xbfc1_9efa_f028_9363),
    (0x3fc0_1d70_4c00_0000, 0xc007_ead7_2752_ce73),
    (0x400d_7f23_61c0_0000, 0x3ffe_1ea1_ade4_aaa7),
    (0x401f_bceb_7950_0000, 0x4007_e7b4_d29a_d380),
    (0x4079_27c1_88a2_0000, 0x4021_4e3a_8807_5e39),
    (0x3f41_e204_56c8_b439, 0xc025_add2_03cd_1b8a),
];
const SINH: &[(u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x000c_abd6_69e4_f2c8),
    (0x800c_8798_8cc1_a87f, 0x800c_8798_8cc1_a87f),
    (0x761d_c0de_0e78_ea8a, 0x7ff0_0000_0000_0000),
    (0xe02e_553e_510c_4619, 0xfff0_0000_0000_0000),
    (0x0183_a8b5_7bb9_8f3a, 0x0183_a8b5_7bb9_8f3a),
    (0x3fed_1671_8280_0000, 0x3ff0_a18d_423a_3212),
    (0xbfd0_3d8b_bd00_0000, 0xbfd0_6a4f_0a1a_05e9),
    (0xbfee_b1e9_1b80_0000, 0xbff1_cfca_f15c_8bf6),
    (0xc010_ef7d_1720_0000, 0xc041_3e0d_82d4_daad),
    (0xc048_e59a_26a0_0000, 0xc45c_95ee_c9f1_ad99),
    (0xbf4f_94ef_d126_e979, 0xbf4f_94f0_232e_e2be),
];
const TAN: &[(u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x000c_abd6_69e4_f2c8),
    (0x800c_8798_8cc1_a87f, 0x800c_8798_8cc1_a87f),
    (0x761d_c0de_0e78_ea8a, 0xbfe4_3695_5ec9_1cfa),
    (0xe02e_553e_510c_4619, 0xc021_ac23_20fa_ed8d),
    (0x0183_a8b5_7bb9_8f3a, 0x0183_a8b5_7bb9_8f3a),
    (0x3fed_1671_8280_0000, 0x3ff4_89ff_41f0_f5e0),
    (0xbfd0_3d8b_bd00_0000, 0xbfd0_9924_d6aa_5406),
    (0xbfee_b1e9_1b80_0000, 0xbff6_d0d1_f6fb_4d0a),
    (0xc010_ef7d_1720_0000, 0xbffe_d851_9415_bc69),
    (0xc048_e59a_26a0_0000, 0x3fe0_52f4_0081_27da),
    (0xbf4f_94ef_d126_e979, 0xbf4f_94f0_7536_df81),
];
const ATAN2: &[(u64, u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x8f23_6365_b2ea_ce55, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x4068_7d6c_5bd4_0000, 0x0000_108e_9723_ab1f),
    (0x800c_8798_8cc1_a87f, 0x3fdc_1e3c_1800_0000, 0x801c_84da_474d_35f4),
    (0x761d_c0de_0e78_ea8a, 0x9882_d18f_e8fe_2abb, 0x3ff9_21fb_5444_2d18),
    (0xe02e_553e_510c_4619, 0xfcfb_edbf_ba25_29d0, 0xc009_21fb_5444_2d18),
    (0x0183_a8b5_7bb9_8f3a, 0xa536_e9de_84d4_4cbf, 0x4009_21fb_5444_2d18),
    (0x3fc0_1d70_4c00_0000, 0xc019_35e9_dd80_0000, 0x4008_f913_d28a_8601),
    (0xbfd0_3d8b_bd00_0000, 0xc013_cef0_7df0_0000, 0xc008_b921_14f8_bb90),
    (0xbfee_b1e9_1b80_0000, 0x3f31_1525_fc6a_7efa, 0xbff9_20de_6302_e56c),
    (0x400d_7f23_61c0_0000, 0x3f48_5e35_5810_624e, 0x3ff9_2127_d720_c264),
    (0xc048_e59a_26a0_0000, 0x3fef_2241_e180_0000, 0xbff8_d1f5_91ca_83a0),
    (0xbf4f_94ef_d126_e979, 0xc08d_84df_7e78_0000, 0xc009_21fa_cb52_64da),
];
const HYPOT: &[(u64, u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x8f23_6365_b2ea_ce55, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x4068_7d6c_5bd4_0000, 0x4068_7d6c_5bd4_0000),
    (0x800c_8798_8cc1_a87f, 0x3fdc_1e3c_1800_0000, 0x3fdc_1e3c_1800_0000),
    (0x761d_c0de_0e78_ea8a, 0x9882_d18f_e8fe_2abb, 0x761d_c0de_0e78_ea8a),
    (0xe02e_553e_510c_4619, 0xfcfb_edbf_ba25_29d0, 0x7cfb_edbf_ba25_29d0),
    (0x0183_a8b5_7bb9_8f3a, 0xa536_e9de_84d4_4cbf, 0x2536_e9de_84d4_4cbf),
    (0x3fed_1671_8280_0000, 0x400d_7f23_61c0_0000, 0x400e_613a_7f54_ce28),
    (0xbfd0_3d8b_bd00_0000, 0xc013_cef0_7df0_0000, 0x4013_d597_b660_ab75),
    (0xbfee_b1e9_1b80_0000, 0x3f31_1525_fc6a_7efa, 0x3fee_b1e9_2e83_8f6a),
    (0xc010_ef7d_1720_0000, 0x3f26_492e_1374_bc6b, 0x4010_ef7d_175a_a72f),
    (0xc048_e59a_26a0_0000, 0x3fef_2241_e180_0000, 0x4048_e6d1_9626_41e5),
    (0xbf4f_94ef_d126_e979, 0xc08d_84df_7e78_0000, 0x408d_84df_7e78_10e5),
];
const HYPOT3: &[(u64, u64, u64, u64)] = &[
    (0x7ff8_0000_0000_0000, 0x8f23_6365_b2ea_ce55, 0xbfd7_be57_5380_0000, 0x7ff8_0000_0000_0000),
    (0x000c_abd6_69e4_f2c8, 0x4068_7d6c_5bd4_0000, 0x3fcb_64c9_0600_0000, 0x4068_7d6d_50f6_4774),
    (0x800c_8798_8cc1_a87f, 0x3fdc_1e3c_1800_0000, 0xbf21_f199_da1c_ac08, 0x3fdc_1e3c_2ee6_df98),
    (0x761d_c0de_0e78_ea8a, 0x9882_d18f_e8fe_2abb, 0xb8ab_8986_8e42_e8e9, 0x761d_c0de_0e78_ea8a),
    (0xe02e_553e_510c_4619, 0xfcfb_edbf_ba25_29d0, 0xf918_a8b4_1a88_a9ee, 0x7cfb_edbf_ba25_29d0),
    (0x0183_a8b5_7bb9_8f3a, 0xa536_e9de_84d4_4cbf, 0xe8a4_6341_bd58_ba6b, 0x68a4_6341_bd58_ba6b),
    (0x3fed_1671_8280_0000, 0x400d_7f23_61c0_0000, 0x3fe4_b91a_34c0_0000, 0x400e_d181_4bf1_08fd),
    (0xbfd0_3d8b_bd00_0000, 0xc013_cef0_7df0_0000, 0x3fe1_b513_6c80_0000, 0x4013_f51c_92f7_c8dd),
    (0xbfee_b1e9_1b80_0000, 0x3f31_1525_fc6a_7efa, 0x401f_bceb_7950_0000, 0x401f_f813_b1e9_d981),
    (0xc010_ef7d_1720_0000, 0x3f26_492e_1374_bc6b, 0xc021_c051_ff00_0000, 0x4023_aadf_e6d0_2eaf),
    (0xc048_e59a_26a0_0000, 0x3fef_2241_e180_0000, 0x4079_27c1_88a2_0000, 0x4079_58de_a925_81a2),
    (0xbf4f_94ef_d126_e979, 0xc08d_84df_7e78_0000, 0xbf42_d4dc_d70a_3d71, 0x408d_84df_7e78_16e5),
];
