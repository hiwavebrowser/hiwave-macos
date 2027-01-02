//! Original HiWave binary64 mathematics.
//!
//! Every kernel is written for this project: no code or tables from fdlibm, glibc, V8, CORE-MATH, RLIBM,
//! or another library. The path is a single deterministic `f64` evaluation (no `mul_add`), so aarch64 and
//! x86_64 produce the same bits.

#![forbid(unsafe_code)]

mod cbrt;
mod exp;
mod hyper;
mod hypot;
mod inverse;
mod kernel;
mod log;
mod parse;
mod pow;
mod reduce;
mod sincos;
mod sincos_consts;
mod srgb;
mod tables;
mod tan;

#[cfg(test)]
mod tests;

pub use cbrt::cbrt;
pub use exp::{exp, expm1};
pub use hyper::{acosh, asinh, atanh, cosh, sinh, tanh};
pub use hypot::hypot;
pub use inverse::{acos, asin, atan, atan2};
pub use log::{log, log10, log1p, log2};
pub use parse::parse_decimal;
pub use pow::pow;
pub use sincos::{cos, sin};
pub use srgb::{
    linear_to_srgb, linear_to_srgb_f32, srgb8_to_linear, srgb_to_linear, srgb_to_linear_f32,
};
pub use tan::tan;
