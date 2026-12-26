//! `toLowerCase` and `toUpperCase`. The mappings are the standard library's, which are Unicode's, and [`newer`] and
//! [`letter`] add what Chrome 148 has from Unicode 17 and Rust's Unicode 16 does not.
use super::text::{each, fill, lend, work, Lent, Unit};
use crate::Out;
use sg_vm::{Halt, Local, Scope, Store};

/// What changing the case of a text comes to.
enum Change {
    Nothing,
    /// Only letters of ASCII, which keep their places.
    Ascii,
    /// `len` units, `wide` if one is above 255.
    Other { len: usize, wide: bool },
}

/// `text` in upper or lower case. A text that is so already is given back itself.
pub(super) fn change<'s, S: Store>(cx: &'s Scope<'_, S>, text: Local<'s>, upper: bool) -> Out<'s> {
    // The first letter that changes; the other 25 follow it.
    let first = u16::from(if upper { b'a' } else { b'A' });
    let change = lend(cx, text, |t| -> Result<Change, Halt> {
        cx.charge(work(t.len()))?;
        let (above, turned) = each!(t, units => units.iter().fold((false, false), |(above, turned), u| {
            (above | (u.unit() > 127), turned | (u.unit().wrapping_sub(first) < 26))
        }));
        if !above {
            return Ok(if turned { Change::Ascii } else { Change::Nothing });
        }
        let (mut len, mut wide, mut changed) = (0, false, false);
        walk(cx, t, upper, |u| {
            changed |= len >= t.len() || t.at(len) != u;
            wide |= u > 255;
            len += 1;
        })?;
        Ok(if changed || len != t.len() { Change::Other { len, wide } } else { Change::Nothing })
    })?;
    match change {
        Change::Nothing => Ok(text),
        Change::Ascii => {
            let len = lend(cx, text, |t| t.len());
            fill(cx, len, false, |out| {
                lend(cx, text, |t| out.put_with(t, |u| if u.wrapping_sub(first) < 26 { u ^ 0x20 } else { u }));
                Ok(())
            })
        }
        Change::Other { len, wide } => fill(cx, len, wide, |out| lend(cx, text, |t| walk(cx, t, upper, |u| out.push(u)))),
    }
}

/// Gives `out` each unit of the changed text. Half a surrogate pair stays as it is.
fn walk<S: Store>(cx: &Scope<'_, S>, text: Lent, upper: bool, mut out: impl FnMut(u16)) -> Result<(), Halt> {
    let mut at = 0;
    while at < text.len() {
        if at % 64 == 0 {
            cx.charge(1)?;
        }
        let Some(c) = point(text, at) else {
            out(text.at(at));
            at += 1;
            continue;
        };
        at += c.len_utf16();
        if c == 'Σ' && !upper && ends_word(cx, text, at - 1)? {
            out('ς' as u16);
        } else {
            turn(c, upper, |c| c.encode_utf16(&mut [0; 2]).iter().for_each(|u| out(*u)));
        }
    }
    Ok(())
}

/// The character that starts at `at`, unless that is half a pair.
fn point(text: Lent, at: usize) -> Option<char> {
    let next = if at + 1 < text.len() { text.at(at + 1) } else { 0 };
    char::decode_utf16([text.at(at), next]).next()?.ok()
}

/// The character that ends before `at`, unless that is half a pair.
fn point_before(text: Lent, at: usize) -> Option<char> {
    match at.checked_sub(2).and_then(|start| point(text, start)) {
        Some(c) if c.len_utf16() == 2 => Some(c),
        _ => char::from_u32(u32::from(text.at(at - 1))),
    }
}

fn turn(c: char, upper: bool, mut out: impl FnMut(char)) {
    match newer(c, upper) {
        Some(other) => out(other),
        None if upper => c.to_uppercase().for_each(out),
        None => c.to_lowercase().for_each(out),
    }
}

/// The other case of a letter that came with Unicode 17.
fn newer(c: char, upper: bool) -> Option<char> {
    let c = u32::from(c);
    char::from_u32(match (c, upper) {
        (0xA7CE | 0xA7D2 | 0xA7D4, false) => c + 1,
        (0xA7CF | 0xA7D3 | 0xA7D5, true) => c - 1,
        (0x16EA0..=0x16EB8, false) => c + 27,
        (0x16EBB..=0x16ED3, true) => c - 27,
        _ => return None,
    })
}

/// What a character is to a capital sigma near it (`Final_Sigma` in Unicode's SpecialCasing).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Letter {
    /// Looked past, a letter or not: `Case_Ignorable`.
    Ignored,
    Cased,
    Other,
}

/// Whether the sigma at `at` has a letter before it and none after.
fn ends_word<S: Store>(cx: &Scope<'_, S>, text: Lent, at: usize) -> Result<bool, Halt> {
    let mut start = at;
    let before = loop {
        if start == 0 {
            return Ok(false);
        }
        cx.charge(1)?;
        let c = point_before(text, start);
        start -= c.map_or(1, char::len_utf16);
        match c.map_or(Letter::Other, letter) {
            Letter::Ignored => {}
            other => break other,
        }
    };
    if before != Letter::Cased {
        return Ok(false);
    }
    let mut end = at + 1;
    while end < text.len() {
        cx.charge(1)?;
        let c = point(text, end);
        end += c.map_or(1, char::len_utf16);
        match c.map_or(Letter::Other, letter) {
            Letter::Ignored => {}
            other => return Ok(other != Letter::Cased),
        }
    }
    Ok(true)
}

fn letter(c: char) -> Letter {
    match u32::from(c) {
        0x1ACF..=0x1ADD | 0x1AE0..=0x1AEB | 0xA7F1 | 0x10EC5 | 0x10EFA..=0x10EFB | 0x11B60 | 0x11B62..=0x11B64 | 0x11B66 => {
            return Letter::Ignored
        }
        0x11DD9 | 0x16FF2..=0x16FF3 | 0x1E6E3 | 0x1E6E6 | 0x1E6EE..=0x1E6EF | 0x1E6F5 | 0x1E6FF => return Letter::Ignored,
        0xA7CE | 0xA7CF | 0xA7D2 | 0xA7D4 | 0x16EA0..=0x16EB8 | 0x16EBB..=0x16ED3 => return Letter::Cased,
        0x295 => return Letter::Other,
        _ => {}
    }
    // The standard library knows, and shows it only in what it makes of a sigma that `c` follows: `ς` where the word
    // ends there.
    let goes_on = |text: &[char]| text.iter().collect::<String>().to_lowercase().chars().nth(1) == Some('σ');
    match (goes_on(&['a', 'Σ', c]), goes_on(&['a', 'Σ', c, 'a'])) {
        (true, _) => Letter::Cased,
        (false, true) => Letter::Ignored,
        (false, false) => Letter::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From Chrome for Testing 148.0.7778.216, for each 4096 code points up to U+20000 and then for all the rest: a
    /// hash of every character's lower case, its upper case and what it is to a sigma.
    const CHROME: [u64; 33] = [
        634858732, 726601694, 299728183, 220477786, 81623846, 155703841, 229783836, 303863831, 377943826, 452023821, 465329908,
        600183811, 674263806, 6681531, 822423796, 523903079, 596503694, 460559309, 34145247, 786084703, 386832625, 563176314,
        493491006, 915863692, 92207374, 268551063, 315839407, 3135053, 893418990, 248559735, 666611641, 684078776, 500756817,
    ];

    fn add(hash: &mut u64, n: u64) {
        *hash = (*hash * 31 + n) % 1_000_000_007;
    }

    #[test]
    fn every_character_changes_case_as_in_chrome() {
        let mut hashes = vec![0; CHROME.len()];
        for c in '\0'..=char::MAX {
            let hash = &mut hashes[(u32::from(c) as usize / 4096).min(CHROME.len() - 1)];
            for upper in [false, true] {
                let mut text = String::new();
                turn(c, upper, |c| text.push(c));
                add(hash, text.encode_utf16().count() as u64);
                text.encode_utf16().for_each(|u| add(hash, u64::from(u)));
            }
            add(hash, match letter(c) {
                Letter::Other => 0,
                Letter::Cased => 1,
                Letter::Ignored => 2,
            });
        }
        let differ: Vec<String> = (0..CHROME.len()).filter(|&i| hashes[i] != CHROME[i]).map(|i| format!("U+{:X}", i * 4096)).collect();
        assert!(differ.is_empty(), "not as in Chrome 148, from {differ:?}: has Rust's Unicode ({:?}) moved?", char::UNICODE_VERSION);
    }

    /// When this fails, `newer` and the lists in `letter` have nothing left to add.
    #[test]
    fn rust_does_not_have_the_newer_letters_yet() {
        assert!('\u{A7CE}'.to_lowercase().eq(['\u{A7CE}']), "Rust's Unicode is {:?}", char::UNICODE_VERSION);
    }
}
