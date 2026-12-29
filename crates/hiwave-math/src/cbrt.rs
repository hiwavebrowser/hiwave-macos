//! Cube root by exponent scaling and Newton iteration.

const TWO54: f64 = f64::from_bits(0x4350_0000_0000_0000);

/// The cube root of `x`.
pub fn cbrt(x: f64) -> f64 {
    if x.is_nan() || x.is_infinite() || x == 0.0 {
        return x;
    }
    let mut ax = x.abs();
    let mut bits = ax.to_bits();
    let mut exp = ((bits >> 52) & 0x7FF) as i32;
    let mut scale = 0i32;
    if exp == 0 {
        ax *= TWO54;
        bits = ax.to_bits();
        exp = ((bits >> 52) & 0x7FF) as i32;
        scale = 54;
    }
    let e = exp - 1023 - scale;
    let mut m = f64::from_bits((bits & ((1u64 << 52) - 1)) | (1023u64 << 52));
    let mut k = e % 3;
    if k < 0 {
        k += 3;
    }
    m *= f64::from(1u32 << k);
    let exp3 = (e - k) / 3;
    // Linear guess on `[1, 8)`, then Newton `y ← (2y + m/y²)/3`.
    let mut y = 1.0 + (m - 1.0) / 3.0;
    for _ in 0..7 {
        y = (2.0 * y + m / (y * y)) / 3.0;
    }
    let y = scalbn(y, exp3);
    y.copysign(x)
}

fn scalbn(y: f64, n: i32) -> f64 {
    if n > 1023 {
        return f64::INFINITY * y.signum();
    }
    if n >= -1022 {
        return y * f64::from_bits(((n + 1023) as u64) << 52);
    }
    y * f64::from_bits(((n + 1022 + 1023) as u64) << 52) * 0.5
}
