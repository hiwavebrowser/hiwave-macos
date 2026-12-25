//! Quotients and remainders of magnitudes.
use super::{charge, limbs, mul, Error, Meter};

/// From this many limbs of quotient on, a division is made of two with half the quotient and two products.
/// Measured on x86-64: at 64 limbs there is little in it, at 128 this takes four fifths of the time.
pub const RECURSIVE: usize = 32;

/// Divides by one limb without the machine's 128-bit division, which is a slow call: Möller and Granlund, "Improved
/// division by invariant integers" (2011), algorithm 4.
#[derive(Clone, Copy)]
pub struct Reciprocal {
    /// The divisor, its highest bit set.
    divisor: u64,
    /// `(2^128 - 1) / divisor - 2^64`
    inverse: u64,
}

impl Reciprocal {
    /// `divisor` has its highest bit set.
    fn new(divisor: u64) -> Reciprocal {
        // The quotient is from 2^64 to 2^65 - 1, so dropping its highest bit is subtracting 2^64.
        Reciprocal { divisor, inverse: (u128::MAX / u128::from(divisor.max(1))) as u64 }
    }

    /// Divides `high * 2^64 + low`, where `high` is below the divisor.
    #[inline]
    fn div(self, high: u64, low: u64) -> (u64, u64) {
        let guess = (u128::from(self.inverse) * u128::from(high)).wrapping_add(limbs::wide(high, low));
        let mut quotient = ((guess >> 64) as u64).wrapping_add(1);
        let mut rest = low.wrapping_sub(quotient.wrapping_mul(self.divisor));
        if rest > guess as u64 {
            quotient = quotient.wrapping_sub(1);
            rest = rest.wrapping_add(self.divisor);
        }
        if rest >= self.divisor {
            quotient = quotient.wrapping_add(1);
            rest -= self.divisor;
        }
        (quotient, rest)
    }
}

/// A divisor of one limb, any but zero.
#[derive(Clone, Copy)]
pub struct Small {
    shift: u32,
    by: Reciprocal,
}

impl Small {
    pub fn new(divisor: u64) -> Small {
        let shift = divisor.leading_zeros() & 63;
        Small { shift, by: Reciprocal::new(divisor << shift) }
    }

    /// `a /= divisor`; the remainder is returned.
    pub fn div_rem(self, a: &mut [u64]) -> u64 {
        // The dividend is shifted as the divisor is, a limb at a time. What is shifted out of its top is below
        // 2^63, and so below the divisor.
        let mut rest = a.last().map_or(0, |&top| (limbs::wide(0, top) << self.shift >> 64) as u64);
        for i in (0..a.len()).rev() {
            let below = if i == 0 { 0 } else { a[i - 1] };
            let low = (limbs::wide(a[i], below) << self.shift >> 64) as u64;
            (a[i], rest) = self.by.div(rest, low);
        }
        rest >> self.shift
    }
}

/// `(a / b, a % b)` for trimmed magnitudes, `a` at least as long as `b` and `b` not zero. Either may have zeros at
/// the end.
pub fn div_rem(a: &[u64], b: &[u64], meter: &mut Meter) -> Result<(Vec<u64>, Vec<u64>), Error> {
    charge(meter, a.len())?;
    if let [divisor] = *b {
        let mut quotient = a.to_vec();
        let rest = Small::new(divisor).div_rem(&mut quotient);
        return Ok((quotient, vec![rest]));
    }
    // Shifted so that the divisor's highest bit is set. The dividend's new top limb is below 2^63, and so the
    // dividend is below `b * 2^(64 * quotient.len())`, which every step from here on keeps true of its own part.
    let shift = b.last().map_or(0, |top| top.leading_zeros() & 63);
    let mut b = limbs::shl(b, shift);
    b.pop();
    let mut rest = limbs::shl(a, shift);
    let mut quotient = vec![0; rest.len() - b.len()];
    let by = Reciprocal::new(b[b.len() - 1]);
    let mut at = quotient.len();
    while at > 0 {
        // At most as many limbs of quotient at a time as the divisor has.
        let from = (at - 1) / b.len() * b.len();
        divide(&mut rest[from..at + b.len()], &b, by, &mut quotient[from..at], meter)?;
        at = from;
    }
    rest.truncate(b.len());
    Ok((quotient, limbs::shr(&rest, shift)))
}

/// Leaves `a % b` in `a` and writes `a / b` to `q`. `a` is as long as `b` and `q` together, `q` no longer than `b`,
/// `b` has its highest bit set, and `a < b * 2^(64 * q.len())`. `by` is of the last limb of `b`.
///
/// Recursive division as in Brent and Zimmermann, "Modern computer arithmetic" (2010), 1.4.3, algorithm RecursiveDivRem.
fn divide(a: &mut [u64], b: &[u64], by: Reciprocal, q: &mut [u64], meter: &mut Meter) -> Result<(), Error> {
    if q.len() < RECURSIVE {
        return schoolbook(a, b, by, q, meter);
    }
    if q.len() == b.len() {
        let half = q.len() / 2;
        let (low, high) = q.split_at_mut(half);
        divide(&mut a[half..], b, by, high, meter)?;
        // What is left is below `b`, so the limbs above are zero now.
        return divide(&mut a[..half + b.len()], b, by, low, meter);
    }
    // First by the highest limbs of `b` alone, as many as the quotient has.
    let dropped = b.len() - q.len();
    let (b0, b1) = b.split_at(dropped);
    let top = &mut a[dropped..];
    if limbs::cmp(&top[q.len()..], b1).is_lt() {
        divide(top, b1, by, q, meter)?;
    } else {
        // They are equal. The largest quotient there is, `2^(64 * q.len()) - 1`, leaves `top - b1 * 2^(..) + b1`.
        q.fill(u64::MAX);
        top[q.len()..].fill(0);
        limbs::add(top, b1);
    }
    // Then the rest of `b`. The quotient was too large by 2 at the most.
    let product = mul::mul(q, b0, meter)?;
    let mut below_zero = limbs::sub(a, &product);
    while below_zero {
        limbs::sub(q, &[1]);
        below_zero = !limbs::add(a, b);
    }
    Ok(())
}

/// [`divide`] limb by limb: Knuth, "The art of computer programming", volume 2, 4.3.1, algorithm D. `b` has two
/// limbs or more.
fn schoolbook(a: &mut [u64], b: &[u64], by: Reciprocal, q: &mut [u64], meter: &mut Meter) -> Result<(), Error> {
    let n = b.len();
    let (first, second) = (b[n - 1], b[n - 2]);
    for (i, q) in q.iter_mut().enumerate().rev() {
        if i % 8 == 7 || i == 0 {
            charge(meter, n * 8)?;
        }
        let part = &mut a[i..=i + n];
        let high = part[n];
        // The quotient of the first three limbs by the first two, which is right or 1 too large.
        let (mut guess, mut rest, mut settled) = if high < first {
            let (guess, rest) = by.div(high, part[n - 1]);
            (guess, rest, false)
        } else {
            let (rest, settled) = part[n - 1].overflowing_add(first);
            (u64::MAX, rest, settled)
        };
        while !settled && u128::from(guess) * u128::from(second) > limbs::wide(rest, part[n - 2]) {
            guess -= 1;
            (rest, settled) = rest.overflowing_add(first);
        }
        let above = limbs::sub_mul(&mut part[..n], b, guess);
        let (top, below_zero) = high.overflowing_sub(above);
        part[n] = top;
        if below_zero {
            guess -= 1;
            limbs::add(part, b);
        }
        *q = guess;
    }
    Ok(())
}
