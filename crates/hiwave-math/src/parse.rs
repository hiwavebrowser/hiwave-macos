//! Correctly rounded decimal-to-binary conversion.
//!
//! Short inputs whose significand and power of ten are both exact in `f64` take a multiply or divide.
//! Other inputs in range use a 128-bit product against a table of `10^q`. When the rounding boundary
//! is too close to decide, or the input is out of range, a big-integer fallback rounds once.

use crate::tables::{POW10, POW10_MAX, POW10_MIN};

/// Parse a decimal ASCII number: optional sign, digits, optional fraction, optional exponent.
/// Returns `None` if `s` is not a decimal number.
pub fn parse_decimal(s: &[u8]) -> Option<f64> {
    if s.is_empty() {
        return None;
    }
    let mut i = 0usize;
    let mut neg = false;
    if s[0] == b'+' {
        i = 1;
    } else if s[0] == b'-' {
        neg = true;
        i = 1;
    }
    if i >= s.len() {
        return None;
    }
    let mut stack = [0u8; 64];
    let mut digits_len = 0usize;
    let mut overflow: Vec<u8> = Vec::new();
    let mut frac_digits = 0i32;
    let mut saw_digit = false;
    let mut saw_dot = false;
    while i < s.len() {
        let b = s[i];
        if b == b'.' {
            if saw_dot {
                return None;
            }
            saw_dot = true;
            i += 1;
            continue;
        }
        if b.is_ascii_digit() {
            saw_digit = true;
            // Leading zeros are not part of the significand; zeros after a non-zero digit are.
            let leading = digits_len == 0 && overflow.is_empty() && b == b'0';
            if !leading {
                if overflow.is_empty() && digits_len < stack.len() {
                    stack[digits_len] = b - b'0';
                    digits_len += 1;
                } else {
                    if overflow.is_empty() {
                        overflow.extend_from_slice(&stack[..digits_len]);
                    }
                    overflow.push(b - b'0');
                }
            }
            if saw_dot {
                frac_digits += 1;
            }
            i += 1;
            continue;
        }
        break;
    }
    let digits: &[u8] = if overflow.is_empty() {
        &stack[..digits_len]
    } else {
        &overflow
    };
    if !saw_digit {
        return None;
    }
    let mut exp10 = -frac_digits;
    if i < s.len() && (s[i] == b'e' || s[i] == b'E') {
        i += 1;
        if i >= s.len() {
            return None;
        }
        let mut esign = 1i32;
        if s[i] == b'+' {
            i += 1;
        } else if s[i] == b'-' {
            esign = -1;
            i += 1;
        }
        if i >= s.len() || !s[i].is_ascii_digit() {
            return None;
        }
        let mut ev = 0i32;
        while i < s.len() && s[i].is_ascii_digit() {
            ev = ev.saturating_mul(10).saturating_add(i32::from(s[i] - b'0'));
            if ev > 100_000 {
                ev = 100_000;
            }
            i += 1;
        }
        exp10 = exp10.saturating_add(esign * ev);
    }
    if i != s.len() {
        return None;
    }
    if digits.is_empty() {
        return Some(if neg { -0.0 } else { 0.0 });
    }
    let v = decimal_to_f64(digits, exp10);
    Some(if neg { -v } else { v })
}

fn decimal_to_f64(digits: &[u8], exp10: i32) -> f64 {
    let mut n = 0u64;
    let mut sticky = false;
    let take = digits.len().min(19);
    for &d in &digits[..take] {
        n = n * 10 + u64::from(d);
    }
    if digits.len() > 19 {
        sticky = digits[19..].iter().any(|&d| d != 0);
    }
    let q = exp10 + (digits.len() as i32 - take as i32);
    if !sticky {
        if let Some(v) = fast_exact(n, q) {
            return v;
        }
    }
    if let Some(v) = eisel_lemire(n, q, sticky) {
        return v;
    }
    fallback(digits, exp10)
}

/// 128-bit product against `10^q`. Returns `None` when the halfway case or a subnormal needs the fallback.
fn eisel_lemire(digits: u64, exp10: i32, sticky: bool) -> Option<f64> {
    if digits == 0 {
        return Some(0.0);
    }
    if exp10 < POW10_MIN {
        return Some(0.0);
    }
    if exp10 > POW10_MAX {
        return Some(f64::INFINITY);
    }
    let (hi, lo, tab_exp) = POW10[(exp10 - POW10_MIN) as usize];
    // 192-bit product of the 64-bit digit window and the 128-bit table significand.
    let p_lo = u128::from(lo) * u128::from(digits);
    let p_hi = u128::from(hi) * u128::from(digits);
    let mid = (p_lo >> 64) + (p_hi & u128::from(u64::MAX));
    let high = ((p_hi >> 64) + (mid >> 64)) as u64;
    let mid64 = mid as u64;
    let low64 = p_lo as u64;
    let bl = if high != 0 {
        192 - high.leading_zeros() as i32
    } else if mid64 != 0 {
        128 - mid64.leading_zeros() as i32
    } else if low64 != 0 {
        64 - low64.leading_zeros() as i32
    } else {
        return Some(0.0);
    };
    if bl < 54 {
        return None;
    }
    let shift = bl - 54;
    let mantissa54 = shr192(high, mid64, low64, shift) as u64 & ((1u64 << 54) - 1);
    let round_bit = mantissa54 & 1;
    let mut mantissa = mantissa54 >> 1;
    let rest = sticky || low_bits_nonzero(high, mid64, low64, shift);
    if round_bit == 1 && !rest {
        return None;
    }
    let mut unbiased = bl - 1 + i32::from(tab_exp) - 127;
    if round_bit == 1 && (rest || mantissa & 1 == 1) {
        mantissa += 1;
        if mantissa == (1u64 << 53) {
            mantissa >>= 1;
            unbiased += 1;
        }
    }
    if unbiased > 1023 {
        return Some(f64::INFINITY);
    }
    if unbiased < -1022 {
        return None;
    }
    let biased = unbiased + 1023;
    let frac = mantissa & ((1u64 << 52) - 1);
    Some(f64::from_bits(((biased as u64) << 52) | frac))
}

/// Low 128 bits of the 192-bit value `(high, mid, low)` shifted right by `shift`.
fn shr192(high: u64, mid: u64, low: u64, shift: i32) -> u128 {
    if shift <= 0 {
        return (u128::from(mid) << 64) | u128::from(low);
    }
    let shift = shift as u32;
    if shift < 64 {
        let lo = (low >> shift) | (mid << (64 - shift));
        let hi = (mid >> shift) | (high << (64 - shift));
        (u128::from(hi) << 64) | u128::from(lo)
    } else if shift < 128 {
        let s = shift - 64;
        let lo = if s == 0 {
            mid
        } else {
            (mid >> s) | (high << (64 - s))
        };
        let hi = if s == 0 { high } else { high >> s };
        (u128::from(hi) << 64) | u128::from(lo)
    } else if shift < 192 {
        let s = shift - 128;
        u128::from(if s == 0 { high } else { high >> s })
    } else {
        0
    }
}

fn low_bits_nonzero(high: u64, mid: u64, low: u64, shift: i32) -> bool {
    if shift <= 0 {
        return false;
    }
    let shift = shift as u32;
    if shift < 64 {
        low & ((1u64 << shift) - 1) != 0
    } else if shift == 64 {
        low != 0
    } else if shift < 128 {
        low != 0 || mid & ((1u64 << (shift - 64)) - 1) != 0
    } else if shift == 128 {
        low != 0 || mid != 0
    } else if shift < 192 {
        low != 0 || mid != 0 || high & ((1u64 << (shift - 128)) - 1) != 0
    } else {
        low != 0 || mid != 0 || high != 0
    }
}

fn fast_exact(digits: u64, exp10: i32) -> Option<f64> {
    if digits >= (1u64 << 53) {
        return None;
    }
    let d = digits as f64;
    match exp10 {
        0 => Some(d),
        1..=22 => Some(d * POW10_F64[exp10 as usize]),
        -22..=-1 => Some(d / POW10_F64[(-exp10) as usize]),
        _ => None,
    }
}

/// `10^k` for `k = 0..=22`, all exact in `f64`.
const POW10_F64: [f64; 23] = [
    1.0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
    1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
];

fn fallback(digits: &[u8], exp10: i32) -> f64 {
    let mut num = Big::from_digits(digits);
    let mut den = Big::from_u64(1);
    // digits * 10^exp10. Extra zeros already stripped.
    let shift = exp10 + (digits.len() as i32); // value = 0.digits * 10^shift
    let _ = shift;
    // Reconstruct: integer significand `digits` times 10^exp10.
    if exp10 >= 0 {
        num.mul_pow10(exp10 as u32);
    } else {
        den.mul_pow10((-exp10) as u32);
    }
    ratio_to_f64(&num, &den)
}

struct Big {
    limbs: Vec<u32>,
}

impl Big {
    fn from_u64(n: u64) -> Self {
        let mut limbs = vec![n as u32, (n >> 32) as u32];
        while limbs.last() == Some(&0) {
            limbs.pop();
        }
        Big { limbs }
    }

    fn from_digits(digits: &[u8]) -> Self {
        let mut n = Big { limbs: Vec::new() };
        for &d in digits {
            n.mul_small(10);
            n.add_small(u32::from(d));
        }
        n
    }

    fn add_small(&mut self, by: u32) {
        let mut carry = u64::from(by);
        for limb in &mut self.limbs {
            carry += u64::from(*limb);
            *limb = carry as u32;
            carry >>= 32;
            if carry == 0 {
                return;
            }
        }
        if carry != 0 {
            self.limbs.push(carry as u32);
        }
    }

    fn mul_small(&mut self, by: u32) {
        let mut carry = 0u64;
        for limb in &mut self.limbs {
            carry += u64::from(*limb) * u64::from(by);
            *limb = carry as u32;
            carry >>= 32;
        }
        if carry != 0 {
            self.limbs.push(carry as u32);
        }
    }

    fn mul_pow10(&mut self, mut k: u32) {
        while k > 0 {
            let now = k.min(9);
            self.mul_small(10u32.pow(now));
            k -= now;
        }
    }

    fn bit_len(&self) -> u32 {
        match self.limbs.last() {
            None => 0,
            Some(&hi) => (self.limbs.len() as u32 - 1) * 32 + (32 - hi.leading_zeros()),
        }
    }

    fn is_zero(&self) -> bool {
        self.limbs.is_empty()
    }

    fn shl_bits(&mut self, bits: u32) {
        if self.is_zero() || bits == 0 {
            return;
        }
        let limb_shift = (bits / 32) as usize;
        let bit_shift = bits % 32;
        if bit_shift == 0 {
            let mut n = vec![0u32; limb_shift];
            n.extend_from_slice(&self.limbs);
            self.limbs = n;
            return;
        }
        let mut n = vec![0u32; limb_shift];
        let mut carry = 0u32;
        for &limb in &self.limbs {
            n.push((limb << bit_shift) | carry);
            carry = limb >> (32 - bit_shift);
        }
        if carry != 0 {
            n.push(carry);
        }
        self.limbs = n;
    }

    fn clone_shift(&self, bits: u32) -> Big {
        let mut b = Big {
            limbs: self.limbs.clone(),
        };
        b.shl_bits(bits);
        b
    }

    fn cmp(&self, other: &Big) -> core::cmp::Ordering {
        if self.limbs.len() != other.limbs.len() {
            return self.limbs.len().cmp(&other.limbs.len());
        }
        for (a, b) in self.limbs.iter().rev().zip(other.limbs.iter().rev()) {
            if a != b {
                return a.cmp(b);
            }
        }
        core::cmp::Ordering::Equal
    }

    fn sub(&mut self, other: &Big) {
        let mut borrow = 0i64;
        for i in 0..self.limbs.len() {
            let rhs = if i < other.limbs.len() {
                i64::from(other.limbs[i])
            } else {
                0
            };
            let mut v = i64::from(self.limbs[i]) - rhs - borrow;
            if v < 0 {
                v += 1 << 32;
                borrow = 1;
            } else {
                borrow = 0;
            }
            self.limbs[i] = v as u32;
        }
        while self.limbs.last() == Some(&0) {
            self.limbs.pop();
        }
    }
}

fn ratio_to_f64(num: &Big, den: &Big) -> f64 {
    if num.is_zero() {
        return 0.0;
    }
    let mut n = Big {
        limbs: num.limbs.clone(),
    };
    let mut d = Big {
        limbs: den.limbs.clone(),
    };
    // Scale so 1 <= n/d < 2. `lead` is floor(log2(num/den)).
    let mut lead = 0i32;
    while n.cmp(&d) == core::cmp::Ordering::Less {
        n.shl_bits(1);
        lead -= 1;
        if lead < -1200 {
            return 0.0;
        }
    }
    loop {
        let twice = d.clone_shift(1);
        if n.cmp(&twice) == core::cmp::Ordering::Less {
            break;
        }
        d.shl_bits(1);
        lead += 1;
        if lead > 1200 {
            return f64::INFINITY;
        }
    }
    if lead > 1023 {
        return f64::INFINITY;
    }
    // One rounding: 53 bits for normals, fewer for subnormals.
    let bits = if lead >= -1022 { 53 } else { lead + 1075 };
    if bits <= 0 {
        // Below half the smallest subnormal, unless the value is closer to 2^-1074.
        // Compare num/den with 2^-1075.
        let mut val_n = Big {
            limbs: num.limbs.clone(),
        };
        // num/den ? 2^-1075  <=>  num * 2^1075 ? den
        val_n.shl_bits(1075);
        return if val_n.cmp(den) == core::cmp::Ordering::Greater {
            f64::from_bits(1)
        } else {
            0.0
        };
    }
    n.shl_bits((bits - 1) as u32);
    let (mut q, rem) = div_rem(&n, &d);
    let mut twice = rem.clone_shift(1);
    let round_up = match twice.cmp(&d) {
        core::cmp::Ordering::Greater => true,
        core::cmp::Ordering::Less => false,
        core::cmp::Ordering::Equal => q & 1 == 1,
    };
    twice.limbs.clear();
    if round_up {
        q += 1;
    }
    if lead >= -1022 {
        if q == (1u64 << 53) {
            q >>= 1;
            lead += 1;
            if lead > 1023 {
                return f64::INFINITY;
            }
        }
        let biased = lead + 1023;
        let frac = q & ((1u64 << 52) - 1);
        f64::from_bits(((biased as u64) << 52) | frac)
    } else if q >= (1u64 << 52) {
        // Rounded up into the smallest normal.
        f64::from_bits(1u64 << 52)
    } else {
        f64::from_bits(q)
    }
}

fn div_rem(n: &Big, d: &Big) -> (u64, Big) {
    let mut rem = Big {
        limbs: n.limbs.clone(),
    };
    let mut q = 0u64;
    let nbits = n.bit_len();
    let dbits = d.bit_len();
    if nbits < dbits {
        return (0, rem);
    }
    let shift = nbits - dbits;
    let mut ds = d.clone_shift(shift);
    for i in (0..=shift).rev() {
        q <<= 1;
        if rem.cmp(&ds) != core::cmp::Ordering::Less {
            rem.sub(&ds);
            q |= 1;
        }
        if i > 0 {
            ds = shr1(&ds);
        }
    }
    (q, rem)
}

fn shr1(b: &Big) -> Big {
    let mut limbs = b.limbs.clone();
    let mut carry = 0u32;
    for limb in limbs.iter_mut().rev() {
        let new_carry = *limb & 1;
        *limb = (*limb >> 1) | (carry << 31);
        carry = new_carry;
    }
    while limbs.last() == Some(&0) {
        limbs.pop();
    }
    Big { limbs }
}
