//! IndexedDB keys (https://w3c.github.io/IndexedDB/#key-construct) and their byte encoding.
//!
//! [`Key::encode`] gives bytes whose plain byte order (`memcmp`, SQLite's BLOB order) is the
//! spec's key order, so the database sorts and ranges keys without decoding them:
//! number < date < string < binary < array; strings by UTF-16 code unit (lone surrogates kept);
//! arrays element by element, a shorter prefix first.

use std::cmp::Ordering;

/// A valid key. NaN is not one (construct with [`Key::number`] / [`Key::date`]); -0 is 0.
#[derive(Debug, Clone)]
pub enum Key {
    Number(f64),
    Date(f64),
    /// UTF-16 code units, as JS has them.
    String(Vec<u16>),
    Binary(Vec<u8>),
    Array(Vec<Key>),
}

/// The deepest array nesting a key may have (Chrome's limit, 2000): deeper is a DataError, so a
/// page cannot overflow the stack with a key nested 10^5 deep.
pub const MAX_DEPTH: usize = 2000;

const NUMBER: u8 = 0x10;
const DATE: u8 = 0x20;
const STRING: u8 = 0x30;
const BINARY: u8 = 0x40;
const ARRAY: u8 = 0x50;
/// Ends a string, a binary or an array; below every tag, so a prefix sorts first.
const END: u8 = 0x00;
/// After a 0x00 content byte: that byte, not the end.
const ESCAPE: u8 = 0xFF;

impl Key {
    /// `None` for NaN (a DataError in the bindings).
    pub fn number(n: f64) -> Option<Key> {
        (!n.is_nan()).then(|| Key::Number(if n == 0.0 { 0.0 } else { n }))
    }

    /// `None` for an invalid date (its time value is NaN).
    pub fn date(ms: f64) -> Option<Key> {
        (!ms.is_nan()).then(|| Key::Date(if ms == 0.0 { 0.0 } else { ms }))
    }

    pub fn string(s: &str) -> Key {
        Key::String(s.encode_utf16().collect())
    }

    fn tag(&self) -> u8 {
        match self {
            Key::Number(_) => NUMBER,
            Key::Date(_) => DATE,
            Key::String(_) => STRING,
            Key::Binary(_) => BINARY,
            Key::Array(_) => ARRAY,
        }
    }

    /// The order-preserving bytes.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.encode_into(&mut out);
        out
    }

    fn encode_into(&self, out: &mut Vec<u8>) {
        out.push(self.tag());
        match self {
            Key::Number(n) | Key::Date(n) => out.extend_from_slice(&ordered_f64(*n)),
            Key::String(units) => {
                for unit in units {
                    stuff(&unit.to_be_bytes(), out);
                }
                out.push(END);
            }
            Key::Binary(bytes) => {
                stuff(bytes, out);
                out.push(END);
            }
            Key::Array(items) => {
                for item in items {
                    item.encode_into(out);
                }
                out.push(END);
            }
        }
    }

    /// The key [`Self::encode`] made. `None` for bytes it did not make, or nested deeper than
    /// [`MAX_DEPTH`].
    pub fn decode(bytes: &[u8]) -> Option<Key> {
        let (key, rest) = decode_one(bytes, 0)?;
        rest.is_empty().then_some(key)
    }

    /// How deeply arrays nest (0 for a non-array). Not recursive, so any key can be measured;
    /// build keys only up to [`MAX_DEPTH`], since encoding and comparing recurse.
    pub fn depth(&self) -> usize {
        let mut deepest = 0;
        let mut stack = vec![(self, 0usize)];
        while let Some((key, depth)) = stack.pop() {
            if let Key::Array(items) = key {
                deepest = deepest.max(depth + 1);
                stack.extend(items.iter().map(|item| (item, depth + 1)));
            }
        }
        deepest
    }
}

/// An f64's bits, flipped so that unsigned big-endian order is numeric order.
fn ordered_f64(n: f64) -> [u8; 8] {
    let bits = n.to_bits();
    let ordered = if bits >> 63 == 1 { !bits } else { bits ^ (1 << 63) };
    ordered.to_be_bytes()
}

fn f64_from_ordered(bytes: [u8; 8]) -> f64 {
    let ordered = u64::from_be_bytes(bytes);
    let bits = if ordered >> 63 == 1 { ordered ^ (1 << 63) } else { !ordered };
    f64::from_bits(bits)
}

/// Content bytes with each 0x00 escaped, so `END` is unambiguous and order is kept.
fn stuff(bytes: &[u8], out: &mut Vec<u8>) {
    for &b in bytes {
        out.push(b);
        if b == END {
            out.push(ESCAPE);
        }
    }
}

/// Content bytes up to their `END`, and what follows it.
fn unstuff(mut bytes: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    let mut content = Vec::new();
    loop {
        let (&b, rest) = bytes.split_first()?;
        if b != END {
            content.push(b);
            bytes = rest;
            continue;
        }
        match rest.first() {
            Some(&ESCAPE) => {
                content.push(END);
                bytes = &rest[1..];
            }
            _ => return Some((content, rest)),
        }
    }
}

fn decode_one(bytes: &[u8], depth: usize) -> Option<(Key, &[u8])> {
    let (&tag, rest) = bytes.split_first()?;
    match tag {
        NUMBER | DATE => {
            let raw: [u8; 8] = rest.get(..8)?.try_into().ok()?;
            let n = f64_from_ordered(raw);
            let key = if tag == NUMBER { Key::number(n)? } else { Key::date(n)? };
            Some((key, &rest[8..]))
        }
        STRING => {
            let (content, rest) = unstuff(rest)?;
            if content.len() % 2 != 0 {
                return None;
            }
            let units = content.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            Some((Key::String(units), rest))
        }
        BINARY => {
            let (content, rest) = unstuff(rest)?;
            Some((Key::Binary(content), rest))
        }
        ARRAY => {
            if depth >= MAX_DEPTH {
                return None;
            }
            let mut items = Vec::new();
            let mut rest = rest;
            loop {
                let (&next, after) = rest.split_first()?;
                if next == END {
                    return Some((Key::Array(items), after));
                }
                let (item, after) = decode_one(rest, depth + 1)?;
                items.push(item);
                rest = after;
            }
        }
        _ => None,
    }
}

/// The spec's "compare two keys" (`indexedDB.cmp`).
pub fn compare(a: &Key, b: &Key) -> Ordering {
    match a.tag().cmp(&b.tag()) {
        Ordering::Equal => {}
        other => return other,
    }
    match (a, b) {
        (Key::Number(x), Key::Number(y)) | (Key::Date(x), Key::Date(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (Key::String(x), Key::String(y)) => x.cmp(y),
        (Key::Binary(x), Key::Binary(y)) => x.cmp(y),
        (Key::Array(x), Key::Array(y)) => {
            for (p, q) in x.iter().zip(y) {
                match compare(p, q) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
            x.len().cmp(&y.len())
        }
        _ => Ordering::Equal,
    }
}

impl PartialEq for Key {
    fn eq(&self, other: &Key) -> bool {
        compare(self, other) == Ordering::Equal
    }
}

impl Eq for Key {}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Key) -> Option<Ordering> {
        Some(compare(self, other))
    }
}

impl Ord for Key {
    fn cmp(&self, other: &Key) -> Ordering {
        compare(self, other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(units: &[u16]) -> Key {
        Key::String(units.to_vec())
    }

    /// Keys in the spec's order, each strictly below the next.
    fn ascending() -> Vec<Key> {
        vec![
            Key::number(f64::NEG_INFINITY).unwrap(),
            Key::number(-1.5).unwrap(),
            Key::number(-0.0).unwrap(),
            Key::number(f64::MIN_POSITIVE).unwrap(),
            Key::number(3.0).unwrap(),
            Key::number(f64::INFINITY).unwrap(),
            Key::date(-1.0).unwrap(),
            Key::date(0.0).unwrap(),
            s(&[]),
            s(&[0x0000]),
            s(&[0x0000, 0x0000]),
            s(&[0x0062]),
            s(&[0xD800]),
            s(&[0xD83D, 0xDE00]),
            s(&[0xFFFF]),
            Key::Binary(vec![]),
            Key::Binary(vec![0]),
            Key::Binary(vec![0, 0]),
            Key::Binary(vec![1]),
            Key::Binary(vec![255]),
            Key::Array(vec![]),
            Key::Array(vec![Key::number(1.0).unwrap()]),
            Key::Array(vec![Key::number(1.0).unwrap(), Key::Array(vec![Key::number(2.0).unwrap()])]),
            Key::Array(vec![Key::number(1.0).unwrap(), Key::Array(vec![Key::number(3.0).unwrap()])]),
            Key::Array(vec![Key::number(2.0).unwrap()]),
            Key::Array(vec![s(&[0x61])]),
            Key::Array(vec![s(&[0x61, 0x00])]),
            Key::Array(vec![Key::Array(vec![])]),
        ]
    }

    #[test]
    fn compare_and_the_encoding_agree_on_the_spec_order() {
        let keys = ascending();
        for (i, a) in keys.iter().enumerate() {
            for (j, b) in keys.iter().enumerate() {
                assert_eq!(compare(a, b), i.cmp(&j), "compare {a:?} {b:?}");
                assert_eq!(a.encode().cmp(&b.encode()), i.cmp(&j), "bytes {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn every_key_round_trips_through_its_bytes() {
        for key in ascending() {
            let back = Key::decode(&key.encode()).expect("decodes");
            assert_eq!(back.encode(), key.encode(), "{key:?}");
        }
    }

    #[test]
    fn nan_is_not_a_key_and_minus_zero_is_zero() {
        assert!(Key::number(f64::NAN).is_none());
        assert!(Key::date(f64::NAN).is_none());
        assert_eq!(Key::number(-0.0).unwrap().encode(), Key::number(0.0).unwrap().encode());
        assert!(Key::decode(&[0x99]).is_none(), "bytes it did not make");
        assert!(Key::decode(&[STRING, 0x61]).is_none(), "an unterminated string");
    }

    #[test]
    fn keys_nest_at_most_max_depth() {
        let mut key = Key::Number(1.0);
        for _ in 0..MAX_DEPTH {
            key = Key::Array(vec![key]);
        }
        assert_eq!(key.depth(), MAX_DEPTH);
        assert!(Key::decode(&key.encode()).is_some());
        // One deeper: refused on decode; measuring it does not recurse.
        let mut bytes = vec![ARRAY];
        bytes.extend(key.encode());
        bytes.push(END);
        assert!(Key::decode(&bytes).is_none());
        let mut deep = Key::Number(1.0);
        for _ in 0..200_000 {
            deep = Key::Array(vec![deep]);
        }
        assert_eq!(deep.depth(), 200_000);
        // Dropping a deep key recurses too: take it apart from the top first.
        let mut at = deep;
        while let Key::Array(mut items) = at {
            at = items.pop().unwrap_or(Key::Number(0.0));
        }
    }
}
