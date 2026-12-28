//! Constants for `sin` and `cos`.
//!
//! Every number here is derived from π or from the Taylor series of sine and cosine. None of it is taken from
//! glibc, fdlibm, or V8.

/// 2/π as 64-bit limbs of the bits after the binary point, most significant first. 2048 bits.
pub(super) const TWO_OVER_PI: [u64; 32] = [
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
    0x60E2_7BC0_8C6B_47C4,
    0x19C3_67CD_DCE8_092A,
    0x8359_C476_8B96_1CA6,
    0xDDAF_44D1_5719_053E,
    0xA5FF_0705_3F7E_33E8,
    0x32C2_DE4F_9832_7DBB,
    0xC33D_26EF_6B1E_5EF8,
    0x9F3A_1F35_CAF2_7F1D,
];

/// 2/π as a double.
pub(super) const TWO_OVER_PI_F64: f64 = f64::from_bits(0x3FE4_5F30_6DC9_C883);

/// π/2 in four 32-bit pieces, high first, plus the leftover tail.
pub(super) const PIO2_PIECES: [f64; 5] = [
    f64::from_bits(0x3FF9_21FB_5440_0000),
    f64::from_bits(0x3DD0_B461_1A60_0000),
    f64::from_bits(0x3BA3_198A_2E00_0000),
    f64::from_bits(0x397B_839A_2520_0000),
    f64::from_bits(0x3712_7044_533E_63A0),
];

/// π/2 as a double-double.
pub(super) const PIO2_HI: f64 = f64::from_bits(0x3FF9_21FB_5444_2D18);
pub(super) const PIO2_LO: f64 = f64::from_bits(0x3C91_A626_3314_5C07);

/// π/4 as a double.
pub(super) const PIO4: f64 = f64::from_bits(0x3FE9_21FB_5444_2D18);

/// Double-double coefficients of `(sin(x)/x - 1) / x²`, high then low, for `x²` through the 11th power.
pub(super) const SIN_DD: [(f64, f64); 11] = [
    (
        f64::from_bits(0xBFC5_5555_5555_5555),
        f64::from_bits(0xBC65_5555_5555_5555),
    ),
    (
        f64::from_bits(0x3F81_1111_1111_1111),
        f64::from_bits(0x3C01_1111_1111_1111),
    ),
    (
        f64::from_bits(0xBF2A_01A0_1A01_A01A),
        f64::from_bits(0xBB6A_01A0_1A01_A01A),
    ),
    (
        f64::from_bits(0x3EC7_1DE3_A556_C734),
        f64::from_bits(0xBB6C_154F_8DDC_6C00),
    ),
    (
        f64::from_bits(0xBE5A_E645_67F5_44E4),
        f64::from_bits(0x3AFC_062E_06D1_F209),
    ),
    (
        f64::from_bits(0x3DE6_1246_13A8_6D09),
        f64::from_bits(0x3A8F_28E0_CC74_8EBE),
    ),
    (
        f64::from_bits(0xBD6A_E7F3_E733_B81F),
        f64::from_bits(0xB9E1_D865_6B0E_E8CB),
    ),
    (
        f64::from_bits(0x3CE9_52C7_7030_AD4A),
        f64::from_bits(0x398A_C981_465D_DC6C),
    ),
    (
        f64::from_bits(0xBC62_F49B_4681_4157),
        f64::from_bits(0xB8F2_650F_61DB_DCB4),
    ),
    (
        f64::from_bits(0x3BD7_1B8E_F6DC_F572),
        f64::from_bits(0xB87D_043A_E40C_4647),
    ),
    (
        f64::from_bits(0xBB47_61B4_1316_381A),
        f64::from_bits(0x37D3_423C_7D91_404F),
    ),
];

/// Double-double coefficients of `(cos(x) - 1) / x²`, high then low.
pub(super) const COS_DD: [(f64, f64); 11] = [
    (f64::from_bits(0xBFE0_0000_0000_0000), 0.0),
    (
        f64::from_bits(0x3FA5_5555_5555_5555),
        f64::from_bits(0x3C45_5555_5555_5555),
    ),
    (
        f64::from_bits(0xBF56_C16C_16C1_6C17),
        f64::from_bits(0x3BEF_49F4_9F49_F49F),
    ),
    (
        f64::from_bits(0x3EFA_01A0_1A01_A01A),
        f64::from_bits(0x3B3A_01A0_1A01_A01A),
    ),
    (
        f64::from_bits(0xBE92_7E4F_B778_9F5C),
        f64::from_bits(0xBB3C_BBC0_5B4F_A99A),
    ),
    (
        f64::from_bits(0x3E21_EED8_EFF8_D898),
        f64::from_bits(0xBAC2_AEC9_59E1_4C06),
    ),
    (
        f64::from_bits(0xBDA9_3974_A8C0_7C9D),
        f64::from_bits(0xBA30_5D6F_8A2E_FD1F),
    ),
    (
        f64::from_bits(0x3D2A_E7F3_E733_B81F),
        f64::from_bits(0x39A1_D865_6B0E_E8CB),
    ),
    (
        f64::from_bits(0xBCA6_8278_63B9_7D97),
        f64::from_bits(0xB94E_EC01_221A_8B0B),
    ),
    (
        f64::from_bits(0x3C1E_542B_A402_0225),
        f64::from_bits(0x387E_A72B_4AFE_3C2F),
    ),
    (
        f64::from_bits(0xBB90_CE39_6DB7_F853),
        f64::from_bits(0x383A_EBCD_BD20_331C),
    ),
];
