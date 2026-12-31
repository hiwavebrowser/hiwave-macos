//! `Math.sumPrecise`: the exact sum of the numbers, rounded once.
use crate::iterator::{method, Iteration};
use crate::message::{complain, unworded};
use crate::Out;
use sg_vm::{Args, ErrorKind, Key, Kind, Scope, Store};

/// Enough for 2^64 numbers of the largest size.
const LIMBS: usize = 68;
/// So many numbers can be added before a limb could overflow.
const ROOM: u32 = 1 << 30;
const LOW: i64 = 0xffff_ffff;

/// A sum of finite numbers, exact: a whole multiple of 2^-1074, the smallest number there is. Limb `i` counts
/// 2^(32 i) of them and can be negative or too large until [`Exact::carry`].
struct Exact {
    limbs: [i64; LIMBS],
    room: u32,
}

impl Exact {
    fn new() -> Self {
        Exact { limbs: [0; LIMBS], room: ROOM }
    }

    fn add(&mut self, x: f64) {
        let bits = x.to_bits();
        let (exponent, fraction) = ((bits >> 52 & 0x7ff) as usize, bits & ((1 << 52) - 1));
        // A number with exponent 0 has no leading 1 and the scale of exponent 1.
        let whole = if exponent == 0 { fraction } else { fraction | 1 << 52 };
        let place = exponent.saturating_sub(1);
        let parts = u128::from(whole) << (place % 32);
        for (i, limb) in self.limbs.iter_mut().skip(place / 32).take(3).enumerate() {
            let part = (parts >> (32 * i)) as i64 & LOW;
            *limb += if x.is_sign_negative() { -part } else { part };
        }
        self.room -= 1;
        if self.room == 0 {
            self.carry();
        }
    }

    /// Brings every limb but the last, which has the sign, into `0..2^32`.
    fn carry(&mut self) {
        let mut over = 0;
        for limb in &mut self.limbs[..LIMBS - 1] {
            let sum = *limb + over;
            (*limb, over) = (sum & LOW, sum >> 32);
        }
        self.limbs[LIMBS - 1] += over;
        self.room = ROOM;
    }

    /// The nearest number, and of two as near the even one.
    fn rounded(mut self) -> f64 {
        self.carry();
        let negative = self.limbs[LIMBS - 1] < 0;
        if negative {
            self.limbs.iter_mut().for_each(|limb| *limb = -*limb);
            self.carry();
        }
        let bit = |i: usize| self.limbs[i / 32] as u64 >> (i % 32) & 1;
        let Some(top) = (0..LIMBS * 32).rev().find(|&i| bit(i) == 1) else { return 0.0 };
        // The first 53 bits, as the number they are below 2^53. In a number's own bits the exponent follows them, and
        // rounding up into it is right too.
        let shift = top.saturating_sub(52);
        let mut bits = (shift..=top).rev().fold(0, |bits, i| bits << 1 | bit(i));
        if shift > 0 {
            bits += (shift as u64) << 52;
            let half = bit(shift - 1) == 1;
            if half && (bits & 1 == 1 || (0..shift - 1).any(|i| bit(i) == 1)) {
                bits += 1;
            }
        }
        let size = if bits >= f64::INFINITY.to_bits() { f64::INFINITY } else { f64::from_bits(bits) };
        if negative {
            -size
        } else {
            size
        }
    }
}

pub(super) fn sum_precise<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if cx.is_nullish(args.get(0)) {
        return Err(cx.type_error("Math.sumPrecise called on null or undefined"));
    }
    let object = cx.to_object(args.get(0))?;
    let Some(open) = method(cx, object, Key::ITERATOR)? else {
        return Err(complain(cx, "", object, " is not iterable"));
    };
    let iterator = cx.call(open, object, &[])?;
    if !cx.is_object(iterator) {
        return Err(complain(cx, "", iterator, " is not an iterator"));
    }
    let numbers = Iteration::direct(cx, iterator)?;
    if !numbers.can_step(cx) {
        // The message quotes the call as the program has it.
        return Err(unworded(cx, ErrorKind::Type, "The iterator's next is not a function"));
    }
    // What is not finite adds up as it always does. Without any number the sum is -0, and so it stays while all are.
    let (mut exact, mut special, mut only_minus_zero) = (Exact::new(), 0.0, true);
    loop {
        let each = cx.child();
        let Some(value) = numbers.step(&each)? else { break };
        if !matches!(each.kind(value), Kind::Int32 | Kind::Double) {
            let found = each.type_of(value);
            let wrong = each.type_error(&format!("Type of 'Iterator value' must be 'number', found '{found}'"));
            return Err(numbers.close(&each, wrong));
        }
        let x = each.to_number(value)?;
        if x.is_finite() {
            only_minus_zero &= x == 0.0 && x.is_sign_negative();
            exact.add(x);
        } else {
            special += x;
        }
    }
    Ok(cx.number(if special != 0.0 {
        special
    } else if only_minus_zero {
        -0.0
    } else {
        exact.rounded()
    }))
}

#[cfg(test)]
mod tests {
    use super::Exact;

    fn sum(numbers: &[f64]) -> f64 {
        let mut exact = Exact::new();
        numbers.iter().for_each(|x| exact.add(*x));
        exact.rounded()
    }

    /// Pseudo-random numbers of every size.
    fn numbers(count: usize) -> Vec<f64> {
        let mut x = 7_u64;
        let mut next = || {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            f64::from_bits(x ^ x >> 29)
        };
        std::iter::repeat_with(&mut next).filter(|x| x.is_finite()).take(count).collect()
    }

    #[test]
    fn one_number_is_its_own_sum() {
        for x in numbers(20_000).into_iter().chain([f64::MAX, f64::MIN_POSITIVE, 5e-324, 1.0, 2.0_f64.powi(-1022) - 5e-324]) {
            assert_eq!((sum(&[x]), sum(&[-x])), (x, -x));
        }
    }

    /// One addition is rounded the same way by the machine.
    #[test]
    fn two_numbers_add_as_the_machine_adds_them() {
        let numbers = numbers(20_000);
        for (a, b) in numbers.iter().zip(numbers.iter().skip(1)) {
            // Close enough to each other that both count.
            let b = f64::from_bits(b.to_bits() & 0x800f_ffff_ffff_ffff | a.to_bits() & 0x7ff0_0000_0000_0000);
            for (a, b) in [(*a, b), (*a, b / 4.0), (*a, b * 2.0_f64.powi(-53)), (*a, b * 2.0_f64.powi(-54))] {
                assert_eq!(sum(&[a, b]), a + b, "{a:e} + {b:e}");
            }
        }
    }

    #[test]
    fn what_cancels_leaves_nothing() {
        let mut all = numbers(5_000);
        all.extend(all.clone().iter().map(|x| -x));
        all.push(0.1);
        assert_eq!(sum(&all), 0.1);
    }

    #[test]
    fn a_carry_comes_before_a_limb_overflows() {
        let mut exact = Exact::new();
        exact.room = 3;
        for _ in 0..1000 {
            exact.add(f64::MAX);
            exact.add(-1.0);
            exact.room = exact.room.min(3);
        }
        for _ in 0..999 {
            exact.add(-f64::MAX);
        }
        assert_eq!(exact.rounded(), f64::MAX);
    }
}
