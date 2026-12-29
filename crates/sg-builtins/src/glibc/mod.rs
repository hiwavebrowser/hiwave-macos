//! `Math` kernels. The implementations live in `hiwave-math`; this folder keeps the `sin`/`cos` path the
//! earlier replacement landed in, and now re-exports the rest of the original kernels too.

pub(crate) use hiwave_math::{
    acos, acosh, asin, asinh, atan, atan2, atanh, cbrt, cos, cosh, exp, expm1, hypot, log, log10,
    log1p, log2, pow, sin, sinh, tan, tanh,
};

#[cfg(test)]
mod tests;
