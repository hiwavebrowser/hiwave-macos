//! `Math`.
//!
//! Where the language only asks for an approximation (the logarithms, the powers, the circular and hyperbolic
//! functions) each function calls the platform's mathematics. V8 has code of its own for most of them, so the last
//! digits can differ from Chrome's, and from one platform to the next: a known difference, until the engine carries
//! the same code. `sin` and `cos` are the first to carry it: V8 takes them from glibc, and they are computed by
//! glibc's steps in [`crate::glibc`], so their results have Chrome's bits on every platform.
use crate::{absent, glibc, global, Out};
use sg_vm::{Args, Attrs, Halt, Key, NativeFn, Scope, Store};
use std::f64::consts;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let math = cx.object()?;
    // In V8's order: the functions, the constants, and then the two that came to the language last.
    let functions: [(&str, u32, NativeFn<S>); 35] = [
        ("abs", 1, abs::<S>),
        ("acos", 1, acos::<S>),
        ("acosh", 1, acosh::<S>),
        ("asin", 1, asin::<S>),
        ("asinh", 1, asinh::<S>),
        ("atan", 1, atan::<S>),
        ("atanh", 1, atanh::<S>),
        ("atan2", 2, atan2::<S>),
        ("ceil", 1, ceil::<S>),
        ("cbrt", 1, cbrt::<S>),
        ("expm1", 1, expm1::<S>),
        ("clz32", 1, clz32::<S>),
        ("cos", 1, cos::<S>),
        ("cosh", 1, cosh::<S>),
        ("exp", 1, exp::<S>),
        ("floor", 1, floor::<S>),
        ("fround", 1, fround::<S>),
        ("hypot", 2, hypot::<S>),
        ("imul", 2, imul::<S>),
        ("log", 1, log::<S>),
        ("log1p", 1, log1p::<S>),
        ("log2", 1, log2::<S>),
        ("log10", 1, log10::<S>),
        ("max", 2, max::<S>),
        ("min", 2, min::<S>),
        ("pow", 2, pow::<S>),
        ("random", 0, random::<S>),
        ("round", 1, round::<S>),
        ("sign", 1, sign::<S>),
        ("sin", 1, sin::<S>),
        ("sinh", 1, sinh::<S>),
        ("sqrt", 1, sqrt::<S>),
        ("tan", 1, tan::<S>),
        ("tanh", 1, tanh::<S>),
        ("trunc", 1, trunc::<S>),
    ];
    for (name, length, function) in functions {
        let each = cx.child();
        // `random` keeps where its sequence has got to in itself: one sequence per realm.
        let f = each.closure(name, length, function, false, if name == "random" { 4 } else { 0 })?;
        if name == "random" {
            let (a, b) = (seed(), seed());
            for (slot, word) in [a as u32, (a >> 32) as u32, b as u32, (b >> 32) as u32 | 1].into_iter().enumerate() {
                each.set_slot(f, slot as u8, each.number(f64::from(word)));
            }
        }
        each.define(math, each.key(name)?, f, Attrs::HIDDEN)?;
    }
    let constants = [
        ("E", consts::E),
        ("LN10", consts::LN_10),
        ("LN2", consts::LN_2),
        ("LOG10E", consts::LOG10_E),
        ("LOG2E", consts::LOG2_E),
        ("PI", consts::PI),
        ("SQRT1_2", consts::FRAC_1_SQRT_2),
        ("SQRT2", consts::SQRT_2),
    ];
    for (name, value) in constants {
        cx.define(math, cx.key(name)?, cx.number(value), Attrs::NONE)?;
    }
    cx.method(math, "f16round", 1, f16round::<S>)?;
    // Takes an iterable, and there are no iterators yet.
    absent(&cx, math, &["sumPrecise"])?;
    cx.define(math, Key::TO_STRING_TAG, cx.string("Math")?, Attrs::CONFIGURABLE)?;
    global(&cx, "Math", math)
}

/// Sixty-four bits nothing outside the process can know: the standard library keys its hash maps from the system's
/// random source, differently each time.
fn seed() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish()
}

/// A function of one number.
macro_rules! unary {
    ($($name:ident: $f:expr;)*) => {$(
        fn $name<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
            let f: fn(f64) -> f64 = $f;
            Ok(cx.number(f(cx.to_number(args.get(0))?)))
        }
    )*};
}

/// Past this `acosh` and `asinh` are worked out from the logarithm, as the fork does.
const LARGE: f64 = 67_108_864.0;

unary! {
    abs: f64::abs;
    acos: f64::acos;
    acosh: |n| if n.is_finite() && n > LARGE { n.ln() + consts::LN_2 } else { n.acosh() };
    asin: f64::asin;
    asinh: |n| {
        if n.is_finite() && n.abs() > LARGE {
            n.signum() * (n.abs().ln() + consts::LN_2 + 0.25 * n.recip() * n.recip())
        } else {
            n.asinh()
        }
    };
    atan: f64::atan;
    atanh: f64::atanh;
    cbrt: f64::cbrt;
    ceil: f64::ceil;
    cos: glibc::cos;
    cosh: f64::cosh;
    exp: f64::exp;
    expm1: f64::exp_m1;
    floor: f64::floor;
    fround: |n| f64::from(n as f32);
    f16round: to_half;
    log: f64::ln;
    log1p: f64::ln_1p;
    log10: f64::log10;
    log2: f64::log2;
    // A half goes up, also below zero, where `f64::round` goes away from zero.
    round: |n| if n.fract() == -0.5 { n.ceil() } else { n.round() };
    sign: |n| if n == 0.0 { n } else { n.signum() };
    sin: glibc::sin;
    sinh: f64::sinh;
    sqrt: f64::sqrt;
    tan: f64::tan;
    tanh: f64::tanh;
    trunc: f64::trunc;
}

/// The nearest number a 16-bit float holds, a tie going to the one whose last bit is zero.
fn to_half(n: f64) -> f64 {
    if !n.is_finite() || n == 0.0 {
        return n;
    }
    let size = n.abs();
    let exponent = ((size.to_bits() >> 52) & 0x7ff) as i32 - 1023;
    // Eleven significant bits, and below 2^-14 a fixed step of 2^-24. Dividing by a power of two loses nothing.
    let step = 2f64.powi(if exponent < -14 { -24 } else { exponent - 10 });
    let rounded = (size / step).round_ties_even() * step;
    (if rounded >= 65536.0 { f64::INFINITY } else { rounded }).copysign(n)
}

fn atan2<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let y = cx.to_number(args.get(0))?;
    let x = cx.to_number(args.get(1))?;
    Ok(cx.number(y.atan2(x)))
}

fn pow<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let x = cx.to_number(args.get(0))?;
    let y = cx.to_number(args.get(1))?;
    // The language says NaN where the platform's `pow` says 1.
    Ok(cx.number(if y.is_nan() || x.abs() == 1.0 && y.is_infinite() { f64::NAN } else { x.powf(y) }))
}

fn clz32<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.int(cx.to_uint32(args.get(0))?.leading_zeros() as i32))
}

fn imul<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let x = cx.to_uint32(args.get(0))?;
    let y = cx.to_uint32(args.get(1))?;
    Ok(cx.int(x.wrapping_mul(y) as i32))
}

fn hypot<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let mut result = 0f64;
    for arg in args.iter() {
        result = result.hypot(cx.to_number(arg)?);
    }
    Ok(cx.number(result))
}

/// `max` and `min`: every argument becomes a number even after the answer is known to be NaN, and of the two zeros
/// the positive one is the larger.
fn extreme<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>, largest: bool) -> Out<'s> {
    let mut best = if largest { f64::NEG_INFINITY } else { f64::INFINITY };
    for arg in args.iter() {
        let n = cx.to_number(arg)?;
        if best.is_nan() {
            continue;
        }
        best = if n.is_nan() {
            f64::NAN
        } else if best == 0.0 && n == 0.0 && best.is_sign_negative() != n.is_sign_negative() {
            if largest { 0.0 } else { -0.0 }
        } else if largest {
            best.max(n)
        } else {
            best.min(n)
        };
    }
    Ok(cx.number(best))
}

fn max<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    extreme(cx, args, true)
}

fn min<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    extreme(cx, args, false)
}

/// xorshift128+, the state in the function's four slots as 32-bit halves.
fn random<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let f = args.callee();
    let mut words = [0u32; 4];
    for (slot, word) in words.iter_mut().enumerate() {
        *word = cx.to_number(cx.slot(f, slot as u8)?)? as u32;
    }
    let mut a = u64::from(words[0]) | u64::from(words[1]) << 32;
    let b = u64::from(words[2]) | u64::from(words[3]) << 32;
    a ^= a << 23;
    a ^= a >> 17;
    a ^= b ^ (b >> 26);
    for (slot, word) in [b as u32, (b >> 32) as u32, a as u32, (a >> 32) as u32].into_iter().enumerate() {
        cx.set_slot(f, slot as u8, cx.number(f64::from(word)));
    }
    // 53 bits, so every result is a multiple of 2^-53 below 1.
    Ok(cx.number((a.wrapping_add(b) >> 11) as f64 / 9_007_199_254_740_992.0))
}
