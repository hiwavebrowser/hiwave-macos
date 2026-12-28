//! Hashes of keys. A heap has one [`Seed`], which a program cannot know: it could otherwise choose keys that all fall
//! into one bucket.

/// What the hashes of one heap start from.
#[derive(Clone, Copy, Debug)]
pub struct Seed(u64);

/// Odd numbers without a pattern in their bits: from the fractions of the square roots of 2 and 3.
const FIRST: u64 = 0x6A09_E667_F3BC_C909;
const SECOND: u64 = 0xBB67_AE85_84CA_A73B;

/// Both halves of the product: every bit of either factor reaches the result.
const fn fold(a: u64, b: u64) -> u64 {
    let product = a as u128 * b as u128;
    product as u64 ^ (product >> 64) as u64
}

impl Seed {
    /// `random` is the same only where the same hashes are wanted, as in a test.
    pub const fn new(random: u64) -> Seed {
        Seed(fold(random ^ FIRST, SECOND))
    }

    const fn mix(self, state: u64, word: u64) -> u64 {
        // The state is one factor and hides the word; the seed in the other keeps that one from being known.
        fold(state ^ word, SECOND ^ self.0)
    }

    /// Without this last step neighbouring words fall into few buckets with some seeds.
    const fn finish(state: u64) -> u32 {
        (fold(state, FIRST) >> 32) as u32
    }

    /// The hash of a value that is told by one word.
    pub const fn word(self, word: u64) -> u32 {
        Seed::finish(self.mix(self.0, word))
    }

    /// The hash of a value that is told by several words, of which the first says how many. Never 0, so that 0 can say
    /// it has not been worked out.
    pub fn words(self, words: impl Iterator<Item = u64>) -> u32 {
        Seed::finish(words.fold(self.0, |state, word| self.mix(state, word))).max(1)
    }

    /// The hash of a text: the same for the same units, whatever holds them. Never 0 either.
    pub fn units(self, units: &[u16]) -> u32 {
        let fours = units.chunks(4).map(|four| four.iter().rev().fold(0, |word, &unit| word << 16 | u64::from(unit)));
        self.words(std::iter::once(units.len() as u64).chain(fours))
    }
}

#[cfg(test)]
mod tests {
    use super::Seed;
    use std::collections::HashSet;

    #[test]
    fn a_hash_depends_on_the_seed_and_on_every_unit() {
        let (one, two) = (Seed::new(1), Seed::new(2));
        let text: Vec<u16> = (0..11).collect();
        assert_eq!(one.units(&text), one.units(&text.clone()));
        assert_ne!(one.units(&text), two.units(&text));
        assert_ne!(one.word(7), two.word(7));
        let mut seen = HashSet::from([one.units(&text)]);
        for at in 0..text.len() {
            for bit in 0..16 {
                let mut other = text.clone();
                other[at] ^= 1 << bit;
                assert!(seen.insert(one.units(&other)), "unit {at}, bit {bit}");
            }
        }
        // Zeros at the end count.
        assert!((0..9).map(|n| one.units(&vec![0; n])).collect::<HashSet<_>>().len() == 9);
    }

    /// Numbers that follow each other, which programs use most, spread over the buckets as chance would have it.
    #[test]
    fn neighbours_fall_into_different_buckets() {
        for seed in 0..100 {
            let seed = Seed::new(seed);
            let used = |hash: &dyn Fn(u64) -> u32| (0..4096).map(|n| hash(n) & 0x1FFF).collect::<HashSet<_>>().len();
            // 4,096 keys in 8,192 buckets by chance: 3,223 of them used, give or take 25.
            let words = used(&|n| seed.word(n));
            let texts = used(&|n| seed.units(&n.to_string().encode_utf16().collect::<Vec<_>>()));
            assert!((3100..3350).contains(&words) && (3100..3350).contains(&texts), "{words} {texts}");
        }
    }
}
