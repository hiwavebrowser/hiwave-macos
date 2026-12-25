//! The decimal digits of a number, all of them, and the texts cut from them.
//!
//! A double is a whole number times a power of two, so its decimal form ends: `m / 2^k` is `m * 5^k / 10^k`. That
//! form is worked out in whole numbers and rounded once, a half away from zero, so no digit is an estimate.
use sg_vm::number_to_string;

/// A whole number of any size: 32 bits a limb, the least first, the last one not zero.
struct Big(Vec<u32>);

impl Big {
    fn new(n: u64) -> Self {
        let mut limbs = vec![n as u32, (n >> 32) as u32];
        while limbs.last() == Some(&0) {
            limbs.pop();
        }
        Big(limbs)
    }

    fn multiply(&mut self, by: u32) {
        let mut carry = 0u64;
        for limb in &mut self.0 {
            carry += u64::from(*limb) * u64::from(by);
            *limb = carry as u32;
            carry >>= 32;
        }
        if carry != 0 {
            self.0.push(carry as u32);
        }
    }

    /// Times `base` to the power `times`, `most` factors at once; `base` to the power `most` fits a limb.
    fn raise(&mut self, base: u32, most: u32, mut times: u32) {
        while times > 0 {
            let now = times.min(most);
            self.multiply(base.pow(now));
            times -= now;
        }
    }

    /// Divides by `by`, which is not zero, and returns the remainder.
    fn divide(&mut self, by: u32) -> u32 {
        let by = u64::from(by);
        let mut rest = 0u64;
        for limb in self.0.iter_mut().rev() {
            let n = rest << 32 | u64::from(*limb);
            *limb = (n / by) as u32;
            rest = n % by;
        }
        while self.0.last() == Some(&0) {
            self.0.pop();
        }
        rest as u32
    }

    /// Its decimal digits as text, without leading zeros.
    fn into_digits(mut self) -> Vec<u8> {
        let mut digits = Vec::new();
        while !self.0.is_empty() {
            let mut nine = self.divide(1_000_000_000);
            for _ in 0..9 {
                digits.push(b'0' + (nine % 10) as u8);
                nine /= 10;
            }
        }
        while digits.last() == Some(&b'0') {
            digits.pop();
        }
        digits.reverse();
        digits
    }
}

/// `x`, which is finite and not negative, as `m * 2^e`, with `m` odd or `e` not below zero.
fn split(x: f64) -> (u64, i32) {
    if x == 0.0 {
        return (0, 0);
    }
    let bits = x.to_bits();
    let (exponent, fraction) = ((bits >> 52 & 0x7ff) as i32, bits & ((1 << 52) - 1));
    let (m, e) = if exponent == 0 { (fraction, -1074) } else { (fraction | 1 << 52, exponent - 1075) };
    let shift = m.trailing_zeros().min(e.min(0).unsigned_abs());
    (m >> shift, e + shift as i32)
}

/// The number 0.`digits` times ten to the power `point`. Zero has no digits, and its point after one.
struct Decimal {
    digits: Vec<u8>,
    point: i32,
}

impl Decimal {
    /// `x`, finite and not negative, with every digit it has.
    fn exact(x: f64) -> Self {
        if x == 0.0 {
            return Decimal { digits: Vec::new(), point: 1 };
        }
        let (m, e) = split(x);
        let mut n = Big::new(m);
        if e >= 0 {
            n.raise(2, 31, e.unsigned_abs());
        } else {
            n.raise(5, 13, e.unsigned_abs());
        }
        let digits = n.into_digits();
        let point = digits.len() as i32 + e.min(0);
        Decimal { digits, point }
    }

    /// Keeps the first `keep` digits; what is cut rounds them up from a half on.
    fn round(&mut self, keep: i32) {
        let Ok(keep) = usize::try_from(keep) else {
            self.digits.clear();
            return;
        };
        let up = self.digits.get(keep).is_some_and(|d| *d >= b'5');
        self.digits.truncate(keep);
        if !up {
            return;
        }
        // A nine becomes a zero, which need not be written.
        while self.digits.last() == Some(&b'9') {
            self.digits.pop();
        }
        match self.digits.last_mut() {
            Some(d) => *d += 1,
            None => {
                self.digits.push(b'1');
                self.point += 1;
            }
        }
    }

    /// The digit at `place`, counted from the first; before the first and after the last there are zeros.
    fn digit(&self, place: i32) -> char {
        usize::try_from(place).ok().and_then(|i| self.digits.get(i)).map_or('0', |d| char::from(*d))
    }
}

/// `x`, not negative and below 1e21, with `places` digits after the point.
pub(super) fn fixed(x: f64, places: u32) -> String {
    short_fixed(x, places).unwrap_or_else(|| long_fixed(x, places))
}

fn long_fixed(x: f64, places: u32) -> String {
    let mut n = Decimal::exact(x);
    n.round(n.point + places as i32);
    let mut text = String::new();
    if n.point <= 0 {
        text.push('0');
    }
    text.extend((0..n.point).map(|i| n.digit(i)));
    if places > 0 {
        text.push('.');
        text.extend((n.point..n.point + places as i32).map(|i| n.digit(i)));
    }
    text
}

/// As [`fixed`], for few places: 53 bits times 10^22 fit 128, so the product is exact and one shift rounds it.
fn short_fixed(x: f64, places: u32) -> Option<String> {
    if places > 22 || x >= 9_007_199_254_740_992.0 {
        return None;
    }
    let (m, e) = split(x);
    let n = u128::from(m) * 10u128.pow(places);
    let n = match e {
        0 => n,
        _ => (n.checked_shr(e.unsigned_abs() - 1).unwrap_or(0) + 1) >> 1,
    };
    // One digit at least before the point.
    let mut text = format!("{n:0>width$}", width = places as usize + 1);
    if places > 0 {
        text.insert(text.len() - places as usize, '.');
    }
    Some(text)
}

/// `n` to `count` digits as `d.ddde±x`.
fn with_exponent(n: &Decimal, count: i32) -> String {
    let mut text = String::from(n.digit(0));
    if count > 1 {
        text.push('.');
        text.extend((1..count).map(|i| n.digit(i)));
    }
    let exponent = n.point - 1;
    text.push_str(if exponent < 0 { "e-" } else { "e+" });
    text + &exponent.unsigned_abs().to_string()
}

/// `x`, not negative, as one digit, `places` more and an exponent; without `places` as many digits as `x` needs.
pub(super) fn exponential(x: f64, places: Option<u32>) -> String {
    let (n, count) = match places {
        Some(places) => {
            let mut n = Decimal::exact(x);
            n.round(places as i32 + 1);
            (n, places as i32 + 1)
        }
        None => {
            let n = shortest(x);
            let count = n.digits.len() as i32;
            (n, count)
        }
    };
    with_exponent(&n, count)
}

/// `x`, not negative, to `count` digits, with an exponent where the language wants one.
pub(super) fn precision(x: f64, count: u32) -> String {
    let count = count as i32;
    let mut n = Decimal::exact(x);
    n.round(count);
    if n.point < -5 || n.point > count {
        return with_exponent(&n, count);
    }
    let mut text = String::new();
    if n.point <= 0 {
        text.push_str("0.");
        text.extend((n.point..count).map(|i| n.digit(i)));
        return text;
    }
    text.extend((0..n.point).map(|i| n.digit(i)));
    if n.point < count {
        text.push('.');
        text.extend((n.point..count).map(|i| n.digit(i)));
    }
    text
}

/// The digits `x`'s own text has: the fewest that read back as `x`.
fn shortest(x: f64) -> Decimal {
    let text = number_to_string(x);
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let (whole, part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let mut point = whole.len() as i32 + exponent.parse::<i32>().unwrap_or(0);
    let all: Vec<u8> = whole.bytes().chain(part.bytes()).collect();
    let zeros = all.iter().take_while(|d| **d == b'0').count();
    let mut digits: Vec<u8> = all.into_iter().skip(zeros).collect();
    while digits.last() == Some(&b'0') {
        digits.pop();
    }
    point = if digits.is_empty() { 1 } else { point - zeros as i32 };
    Decimal { digits, point }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_ways_to_a_fixed_text_agree() {
        for x in [0.0, 0.5, 1.0, 4.0, 0.1, 0.999, 1.005, 123.456, 4503599627370497.5, 9007199254740991.0, 5e-324, 1e-30] {
            for places in 0..=22 {
                assert_eq!(short_fixed(x, places), Some(long_fixed(x, places)), "{x} to {places}");
            }
        }
    }

    #[test]
    fn the_smallest_and_the_largest_number_have_all_their_digits() {
        let (small, large) = (Decimal::exact(f64::from_bits(1)), Decimal::exact(f64::MAX));
        assert_eq!((small.digits.len(), small.point), (751, -323));
        assert_eq!((large.digits.len(), large.point), (309, 309));
        assert!(small.digits.starts_with(b"4940656458412465") && small.digits.ends_with(b"5"));
        assert!(large.digits.starts_with(b"17976931348623157") && large.digits.ends_with(b"8368"));
    }
}
