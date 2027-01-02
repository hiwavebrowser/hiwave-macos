/// The flags of a regular expression, as a set of bits in the order of their letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Flags(u8);

const LETTERS: [u8; 8] = *b"dgimsuvy";

macro_rules! questions {
    ($($name:ident: $letter:literal,)*) => {
        $(pub const fn $name(self) -> bool {
            self.has($letter)
        })*
    };
}

impl Flags {
    /// None if one is no flag or is there twice, or if `u` and `v` both are.
    pub fn parse(text: &[u16]) -> Option<Self> {
        let mut flags = Self::default();
        for &unit in text {
            let bit = 1 << LETTERS.iter().position(|&letter| u16::from(letter) == unit)?;
            if flags.0 & bit != 0 {
                return None;
            }
            flags.0 |= bit;
        }
        (!(flags.unicode() && flags.unicode_sets())).then_some(flags)
    }

    /// The flags as one byte, and back. `None` for a byte that [`Flags::bits`] never gives.
    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn from_bits(bits: u8) -> Option<Self> {
        let flags = Self(bits);
        if flags.unicode() && flags.unicode_sets() {
            None
        } else {
            Some(flags)
        }
    }

    /// Whether the flag with this letter is there.
    pub const fn has(self, letter: u8) -> bool {
        let mut place = 0;
        while place < LETTERS.len() {
            if LETTERS[place] == letter {
                return self.0 & (1 << place) != 0;
            }
            place += 1;
        }
        false
    }

    questions! {
        has_indices: b'd',
        global: b'g',
        ignore_case: b'i',
        multiline: b'm',
        dot_all: b's',
        unicode: b'u',
        unicode_sets: b'v',
        sticky: b'y',
    }

    /// Whether a surrogate pair is one character.
    pub const fn reads_code_points(self) -> bool {
        self.unicode() || self.unicode_sets()
    }

    /// The letters, in the order `flags` shows them.
    pub fn letters(self) -> impl Iterator<Item = char> {
        LETTERS.into_iter().filter(move |&letter| self.has(letter)).map(char::from)
    }
}
