//! A search goes from one place where a match can start to the next. Whatever it passes over, it must find what one
//! attempt after the other finds: a sticky one tries its place and no other, so it is the judge here.
use sg_regexp::{check, Compiled, Flags, Matcher, Memory, Stopped, Text};
use std::cell::Cell;
use std::ops::Range;

type Found = Option<(Range<usize>, Vec<Option<Range<usize>>>)>;

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn compiled(pattern: &[u16], letters: &str) -> Compiled {
    Compiled::compile(pattern, Flags::parse(&units(letters)).unwrap()).unwrap()
}

/// The match from `start` on, with its captures.
fn find(matcher: &Compiled, text: &[u16], points: bool, start: usize) -> Found {
    let mut memory = Memory::default();
    let text = if points { Text::CodePoints(text) } else { Text::Units(text) };
    let found = matcher.find(text, start, &mut memory, &|| false).unwrap();
    found.map(|whole| (whole, memory.captures().collect()))
}

/// Compares every search in `text`, from each of its places, with the attempts one by one.
fn compare(pattern: &[u16], letters: &str, texts: &[Vec<u16>]) {
    let points = letters.contains(['u', 'v']);
    let (free, sticky) = (compiled(pattern, letters), compiled(pattern, &format!("{letters}y")));
    for text in texts {
        let mut expected = None;
        for start in (0..=text.len()).rev() {
            expected = find(&sticky, text, points, start).or(expected);
            let pattern = String::from_utf16_lossy(pattern);
            assert_eq!(find(&free, text, points, start), expected, "/{pattern}/{letters} from {start} of {text:x?}");
        }
    }
}

#[test]
fn a_search_finds_what_single_attempts_find() {
    let texts: Vec<Vec<u16>> = [
        "", "a", "ab", "\r\n", "one\r\ntwo\nthree\rfour", "aXbxcab", "k K \u{212a} s S \u{17f}", "\u{e9}\u{c9}\u{100}\u{101}\u{2028}",
        "\u{1f438}a\u{1f438}\u{1f439}", " \u{3000}\u{a0}x\u{feff}", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab",
    ]
    .iter()
    .map(|text| units(text))
    .chain([vec![0xD83D], vec![0xDC38, 0xD83D, 0x61], vec![0x61, 0xD83D, 0xDC38, 0xDC38, 0x62], vec![0xD83D, 0xD83D, 0xDC38]])
    .collect();
    let patterns = [
        r"\r\n?|\n", r"(\r\n|\n|\r)", "ab", "a?b", "a*b", "(a)?(b)", "(?:a|b?)c", "x*", "", "(?:)", "a|", "|a", "[]", "[]|a", "[^]", "[^a]", "a{0}b",
        "a{0}", "a{2}", "(?:a{2})+b", r"\b", r"\bb", r"\Bb", "^", "^a", "^a|b", "(?=a)", "(?=a)b", "(?!a)b", "(?<=a)b", "(?<!a)b", "(?<=(a))", "$", "$a",
        "a$", r"(?:^|\n)t", r"\s", r"\s+", r"\S", r"\w+", r"\W", r"\d|x", ".", ".b", r"(a)\1", r"\1(a)", r"(?:\1|b)(a)", "k", "s", "[ks]", r"\u212a",
        r"\u017f", r"\u00e9", r"\u0100", r"[\u00e0-\u0110]", r"[\u0100-\u0110\u2000-\u2fff]", r"\ud83d", r"\udc38", r"\ud83d\udc38", r"[\ud83d\udc38]",
        r"[\ud800-\udfff]", r"[a\udc38]", r"[\ue000-\uffff]", "\u{1f438}", "\u{1f438}|a", "[\u{1f438}a]", "(?<n>a)|(?<m>b)", "(((a)))b", "(?:ab|ac)", "(?:ab|cd)",
        "a(b(c))?", "(?:a(?=b))b", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab",
    ];
    for pattern in patterns {
        for letters in ["", "i", "m", "s", "u", "iu", "im", "v", "iv"] {
            let pattern = units(pattern);
            if check(&pattern, Flags::parse(&units(letters)).unwrap()).is_ok() {
                compare(&pattern, letters, &texts);
            }
        }
    }
    for pattern in [r"[\q{ab|c}]", r"[\q{ab|}]", r"[\q{\u{1f438}a|b}]", r"[\w--a]", r"[\s&&\S]", r"\p{Lu}", r"[\p{Lu}--[A-Z]]"] {
        compare(&units(pattern), "v", &texts);
        compare(&units(pattern), "iv", &texts);
    }
}

/// Pseudo-random numbers that are the same in every run.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as usize % n
    }

    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }

    fn pattern(&mut self, depth: usize) -> String {
        const ATOMS: &[&str] = &[
            "a", "b", "k", "s", "ab", r"\n", ".", r"\s", r"\w", r"\W", r"\b", r"\B", "^", "$", "[ab]", "[^a]", "[^]", "[]", r"\u00e9", r"\u0100", r"\u2028", r"\u212a",
            r"[\u0100-\u0110]", r"[k-\u0101]", r"\ud83d", r"\udc38", r"\ud83d\udc38", r"[\ud83d\udc38]", r"\1", "(?=a)", "(?!a)", "(?<=a)", "(?<!b)",
        ];
        const REPEATED: &[&str] = &["*", "+", "?", "{0}", "{2}", "{1,2}", "*?", "+?", "??"];
        let mut out = String::new();
        for _ in 0..=self.below(3) {
            let inner = if depth > 0 && self.below(3) == 0 {
                let (open, inner) = (self.one(&["(", "(?:"]), self.pattern(depth - 1));
                format!("{open}{inner})")
            } else {
                self.one(ATOMS).to_owned()
            };
            out += &inner;
            if self.below(3) == 0 {
                out += self.one(REPEATED);
            }
        }
        if self.below(3) == 0 {
            out = format!("{out}|{}", self.pattern(depth.saturating_sub(1)));
        }
        out
    }

    fn text(&mut self) -> Vec<u16> {
        const UNITS: &[u16] = &[0x61, 0x61, 0x62, 0x6B, 0x73, 0x41, 0x4B, 0x0A, 0x20, 0xE9, 0xC9, 0x100, 0x101, 0x17F, 0x2028, 0x212A, 0xD83D, 0xDC38];
        (0..self.below(12)).map(|_| self.one(UNITS)).collect()
    }
}

#[test]
fn a_search_with_any_pattern_finds_what_single_attempts_find() {
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let mut compared = 0;
    for _ in 0..6000 {
        let (pattern, letters) = (units(&dice.pattern(2)), dice.one(&["", "", "i", "m", "u", "iu", "iv", "ims"]));
        let texts: Vec<_> = (0..4).map(|_| dice.text()).collect();
        if check(&pattern, Flags::parse(&units(letters)).unwrap()).is_ok() {
            compare(&pattern, letters, &texts);
            compared += 1;
        }
    }
    assert!(compared > 3000, "only {compared} patterns were regular expressions");
}

/// How often a search through `text` asked whether to end, and what it found.
fn asked(pattern: &str, text: &[u16], end_at: usize) -> (usize, Result<Option<Range<usize>>, Stopped>) {
    let asked = Cell::new(0);
    let poll = || {
        asked.set(asked.get() + 1);
        asked.get() == end_at
    };
    let found = compiled(&units(pattern), "").find(Text::Units(text), 0, &mut Memory::default(), &poll);
    (asked.get(), found)
}

/// A million characters that cannot start a match are a few steps, and still a search that can be ended.
#[test]
fn a_long_scan_is_little_work_and_can_be_ended() {
    let mut text = vec![u16::from(b'a'); 1 << 20];
    for pattern in ["b", "[bc]", "b|c|d|e|f", "bc", r"\s"] {
        let (times, found) = asked(pattern, &text, 0);
        assert_eq!(found, Ok(None), "{pattern}");
        // One attempt per character would ask 256 times.
        assert!((8..=9).contains(&times), "{pattern}: asked {times} times");
        assert_eq!(asked(pattern, &text, 3), (3, Err(Stopped::Interrupted)), "{pattern}");
    }
    text.push(u16::from(b'b'));
    assert_eq!(asked("b|c", &text, 0).1, Ok(Some(1 << 20..(1 << 20) + 1)));
}
