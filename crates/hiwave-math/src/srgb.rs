//! sRGB transfer, from the IEC 61966-2-1 definition, using this crate's `pow`.
//!
//! The 8-bit table is the same formula evaluated once per channel, so a pixel path does not call `pow`.

use crate::pow::pow;
use crate::tables::SRGB8_TO_LINEAR;

/// sRGB channel in `[0, 1]` to linear light.
pub fn srgb_to_linear(c: f64) -> f64 {
    let a = c.abs();
    let y = if a <= 0.04045 {
        a / 12.92
    } else {
        pow((a + 0.055) / 1.055, 2.4)
    };
    y.copysign(c)
}

/// Linear light to an sRGB channel.
pub fn linear_to_srgb(c: f64) -> f64 {
    let a = c.abs();
    let y = if a <= 0.003_130_8 {
        a * 12.92
    } else {
        1.055 * pow(a, 1.0 / 2.4) - 0.055
    };
    y.copysign(c)
}

/// sRGB channel as `f32`.
pub fn srgb_to_linear_f32(c: f32) -> f32 {
    srgb_to_linear(f64::from(c)) as f32
}

/// Linear light as `f32` sRGB.
pub fn linear_to_srgb_f32(c: f32) -> f32 {
    linear_to_srgb(f64::from(c)) as f32
}

/// Linear light of an 8-bit sRGB channel.
pub fn srgb8_to_linear(c: u8) -> f32 {
    SRGB8_TO_LINEAR[c as usize]
}
