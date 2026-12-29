//! Constants for `sin` and `cos`.
//!
//! Every constant here is derived directly from π and the Taylor series of sine and cosine (`1 / k!`). None is
//! taken from glibc, fdlibm, V8, CORE-MATH, or RLIBM.

/// `2 / π` as 64-bit limbs of the bits after the binary point, most significant first (1536 bits).
///
/// The largest finite `f64` has exponent `e = 1023` (`p = e - 52 = 971`), so a 4-limb sliding window starting at
/// `limb_start = (p - 2) / 64 = 15` reads at most limbs `15..=18`.
pub(super) const TWO_OVER_PI: [u64; 24] = [
    0xA2F9_836E_4E44_1529,
    0xFC27_57D1_F534_DDC0,
    0xDB62_9599_3C43_9041,
    0xFE51_63AB_DEBB_C561,
    0xB724_6E3A_424D_D2E0,
    0x0649_2EEA_09D1_921C,
    0xFE1D_EB1C_B129_A73E,
    0xE882_35F5_2EBB_4484,
    0xE99C_7026_B45F_7E41,
    0x3991_D639_8353_39F4,
    0x9C84_5F8B_BDF9_283B,
    0x1FF8_97FF_DE05_980F,
    0xEF2F_118B_5A0A_6D1F,
    0x6D36_7ECF_27CB_09B7,
    0x4F46_3F66_9E5F_EA2D,
    0x7527_BAC7_EBE5_F17B,
    0x3D07_39F7_8A52_92EA,
    0x6BFB_5FB1_1F8D_5D08,
    0x5603_3046_FC7B_6BAB,
    0xF0CF_BC20_9AF4_361D,
    0xA9E3_9161_5EE6_1B08,
    0x6599_855F_14A0_6840,
    0x8DFF_D880_4D73_2731,
    0x0606_1556_CA73_A8C9,
];

/// `2 / π` rounded to `f64`.
pub(super) const TWO_OVER_PI_F64: f64 = f64::from_bits(0x3FE4_5F30_6DC9_C883);

/// `π / 2` split into three exact 32-bit-mantissa `f64` pieces (each having ≥ 21 trailing zero bits so
/// `n * piece` is exact for every integer `|n| < 2^20`) plus a 53-bit tail (`~148` bits total).
pub(super) const PIO2_0: f64 = f64::from_bits(0x3FF9_21FB_5440_0000);
pub(super) const PIO2_1: f64 = f64::from_bits(0x3DD0_B461_1A60_0000);
pub(super) const PIO2_2: f64 = f64::from_bits(0x3BA3_198A_2E00_0000);
pub(super) const PIO2_3: f64 = f64::from_bits(0x397B_839A_2520_49C1);

/// `π / 2` as a double-double (`PIO2_HI + PIO2_LO`, ~106 bits).
pub(super) const PIO2_HI: f64 = f64::from_bits(0x3FF9_21FB_5444_2D18);
pub(super) const PIO2_LO: f64 = f64::from_bits(0x3C91_A626_3314_5C07);

/// `π / 4` rounded to `f64`.
pub(super) const PIO4: f64 = f64::from_bits(0x3FE9_21FB_5444_2D18);

/// `-1 / 3!` split into high + low `f64` (`-1/6`).
pub(super) const S1_HI: f64 = f64::from_bits(0xBFC5_5555_5555_5555);
pub(super) const S1_LO: f64 = f64::from_bits(0xBC65_5555_5555_5555);

/// Taylor coefficients of `sin(r)` from `r^5 / 5!` through `r^17 / 17!`.
pub(super) const SIN_TAIL: [f64; 7] = [
    f64::from_bits(0x3F81_1111_1111_1111), //  1 / 5!
    f64::from_bits(0xBF2A_01A0_1A01_A01A), // -1 / 7!
    f64::from_bits(0x3EC7_1DE3_A556_C734), //  1 / 9!
    f64::from_bits(0xBE5A_E645_67F5_44E4), // -1 / 11!
    f64::from_bits(0x3DE6_1246_13A8_6D09), //  1 / 13!
    f64::from_bits(0xBD6A_E7F3_E733_B81F), // -1 / 15!
    f64::from_bits(0x3CE9_52C7_7030_AD4A), //  1 / 17!
];

/// `1 / 4!` split into high + low `f64` (`1/24`).
pub(super) const C2_HI: f64 = f64::from_bits(0x3FA5_5555_5555_5555);
pub(super) const C2_LO: f64 = f64::from_bits(0x3C45_5555_5555_5555);

/// Taylor coefficients of `cos(r)` from `-r^6 / 6!` through `-r^18 / 18!`.
pub(super) const COS_TAIL: [f64; 7] = [
    f64::from_bits(0xBF56_C16C_16C1_6C17), // -1 / 6!
    f64::from_bits(0x3EFA_01A0_1A01_A01A), //  1 / 8!
    f64::from_bits(0xBE92_7E4F_B778_9F5C), // -1 / 10!
    f64::from_bits(0x3E21_EED8_EFF8_D898), //  1 / 12!
    f64::from_bits(0xBDA9_3974_A8C0_7C9D), // -1 / 14!
    f64::from_bits(0x3D2A_E7F3_E733_B81F), //  1 / 16!
    f64::from_bits(0xBCA6_8278_63B9_7D97), // -1 / 18!
];
