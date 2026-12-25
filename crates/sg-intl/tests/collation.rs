//! The order of texts against Chrome for Testing 148.0.7778.216. The recorded files have one hash for each block of
//! characters and for each 500 pairs of random texts; the programs that made them are in
//! chrome148/record.js.
use sg_intl::compare;
use std::cmp::Ordering;

struct Hash(u32);

impl Hash {
    fn new() -> Self {
        Hash(2_166_136_261)
    }

    fn put(&mut self, x: u32) {
        for part in [x & 255, x >> 8] {
            self.0 = (self.0 ^ part).wrapping_mul(16_777_619);
        }
    }
}

fn order(a: &[u16], b: &[u16]) -> Ordering {
    compare("en", a, b).unwrap_or_else(|| panic!("no answer: {a:x?} {b:x?}"))
}

/// Every character of the first plane with its neighbours: the 256 of a block sorted, and which are equal.
#[test]
fn characters_are_in_chromes_order() {
    let mut bad = Vec::new();
    let mut blocks = 0;
    for line in include_str!("chrome148/characters.txt").lines() {
        let (block, want) = line.split_once(' ').expect("a block and its hash");
        let block = u32::from_str_radix(block, 16).expect("a block");
        let mut units: Vec<u16> = (0..256).map(|i| (block * 256 + i) as u16).collect();
        units.sort_by(|x, y| order(&[*x], &[*y]).then(x.cmp(y)));
        let mut hash = Hash::new();
        for (i, unit) in units.iter().enumerate() {
            hash.put(u32::from(*unit));
            hash.put(u32::from(i > 0 && order(&units[i - 1..i], &[*unit]).is_ne()));
        }
        blocks += 1;
        if format!("{:x}", hash.0) != want {
            bad.push(format!("{block:x}"));
        }
    }
    assert_eq!(blocks, 248);
    assert!(bad.is_empty(), "{} blocks differ: {}", bad.len(), bad.join(" "));
}

struct Random(u32);

impl Random {
    fn next(&mut self, n: u32) -> u32 {
        self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (self.0 >> 8) % n
    }

    fn one(&mut self, (from, to): (u32, u32)) -> u32 {
        from + self.next(to - from + 1)
    }

    fn text(&mut self, set: (u32, u32), other: (u32, u32)) -> Vec<u32> {
        let mut text = Vec::new();
        for _ in 0..self.next(6) {
            let set = if self.next(4) != 0 {
                set
            } else if self.next(2) != 0 {
                other
            } else {
                MARKS
            };
            text.push(self.one(set));
        }
        text
    }
}

/// Marks that combine with the character before them.
const MARKS: (u32, u32) = (0x300, 0x36F);
/// Letters of many scripts, marks, symbols, controls, and characters beyond the first plane.
const SETS: [(u32, u32); 19] = [
    (0x20, 0x7E),
    (0xC0, 0x24F),
    MARKS,
    (0x370, 0x52F),
    (0x590, 0x6FF),
    (0x900, 0x97F),
    (0xE00, 0xEFF),
    (0x1100, 0x11FF),
    (0x2000, 0x206F),
    (0x2100, 0x27BF),
    (0x3000, 0x30FF),
    (0x4E00, 0x9FFF),
    (0xAC00, 0xD7A3),
    (0xFB00, 0xFDFF),
    (0xFE00, 0xFFFF),
    (0, 0x1F),
    (0x1F300, 0x1FAFF),
    (0x20000, 0x2A6DF),
    (0x10330, 0x10FFF),
];

fn units(text: &[u32]) -> Vec<u16> {
    text.iter().flat_map(|c| char::from_u32(*c).expect("no surrogate").encode_utf16(&mut [0; 2]).to_vec()).collect()
}

#[test]
fn random_texts_are_in_chromes_order() {
    let mut random = Random(1);
    let mut bad = Vec::new();
    let mut lines = 0;
    for want in include_str!("chrome148/texts.txt").lines() {
        let mut hash = Hash::new();
        for _ in 0..500 {
            let (set, other) = (SETS[random.next(19) as usize], SETS[random.next(19) as usize]);
            let (a, mut b) = (random.text(set, other), random.text(set, other));
            if random.next(3) == 0 {
                b.splice(0..0, a.iter().copied());
            }
            if random.next(4) == 0 {
                b.clone_from(&a);
                let at = random.next(b.len() as u32 + 1) as usize;
                let set = if random.next(2) != 0 { set } else { MARKS };
                let one = random.one(set);
                if at < b.len() {
                    b[at] = one;
                } else {
                    b.push(one);
                }
            }
            hash.put((order(&units(&a), &units(&b)) as i32 + 1) as u32);
        }
        lines += 1;
        if format!("{:x}", hash.0) != want {
            bad.push(lines);
        }
    }
    assert_eq!(lines, 200);
    assert!(bad.is_empty(), "{} of {lines} lines differ: {bad:?}", bad.len());
}

#[test]
fn what_is_not_known_has_no_answer() {
    let text = |s: &str| s.encode_utf16().collect::<Vec<_>>();
    assert_eq!(compare("en-US", &text("é"), &text("f")), Some(Ordering::Less));
    for locale in ["de", "sv", "EN", "en-GB", ""] {
        assert_eq!(compare(locale, &text("é"), &text("f")), None, "{locale}");
    }
    assert_eq!(compare("en", &[0xD800], &text("a")), None);
    assert_eq!(compare("en", &text("a"), &[0x61, 0xDC00]), None);
}
