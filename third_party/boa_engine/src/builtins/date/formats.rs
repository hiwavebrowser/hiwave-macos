//! HIWAVE PATCH (date-parse-formats): the date strings browsers read besides the specification's own format:
//! `March 10, 2024`, `3/10/2024 5:30 PM`, `Tue, 05 Nov 2024 12:00:00 +0000`. The specification leaves them to the
//! implementation; these are V8's rules.
//!
//! - Numbers fill, in order, a time (one followed by `:`), an offset after a sign, or the date.
//! - A month may be a word, of which three letters count. Text in parentheses is skipped, and so is any other word
//!   before the first number; after it, an unknown word is an error.
//! - A date without a month's name is month, day, year, or year, month, day when the first number is no day. A year
//!   below 50 is 20xx, below 100 19xx, and a missing one is 2001.
//! - A year of four digits, or a sign and six, may start the string, with `-MM` and `-DD` after it.
//! - Without a zone the time is local.

// Adapted from V8 14.8, `src/date/dateparser-inl.h`, `dateparser.h` and `dateparser.cc`.
// Copyright 2011 the V8 project authors. All rights reserved. BSD-3-Clause; see THIRD_PARTY_NOTICES.md.

use super::utils::{make_date, make_day, make_time, time_clip, utc_t};
use crate::context::HostHooks;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token {
    /// The value (at most nine significant digits) and how many digits were written.
    Number(i32, usize),
    /// The first three letters in lower case, padded with NUL, and the word's length.
    Word([u8; 3], usize),
    Symbol(u8),
    Space,
    /// Text in parentheses.
    Comment,
    End,
}

struct Scanner<'a> {
    text: &'a [u16],
    at: usize,
}

fn is_space(c: u16) -> bool {
    matches!(c, 0x09..=0x0D | 0x20 | 0xA0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF)
}

impl Scanner<'_> {
    fn char(&self) -> Option<u16> {
        self.text.get(self.at).copied()
    }

    fn skip_while(&mut self, f: impl Fn(u16) -> bool) -> usize {
        let start = self.at;
        while self.char().is_some_and(&f) {
            self.at += 1;
        }
        self.at - start
    }

    fn next(&mut self) -> Token {
        const DIGITS: std::ops::RangeInclusive<u16> = 0x30..=0x39;
        let Some(c) = self.char() else { return Token::End };
        let start = self.at;
        if DIGITS.contains(&c) {
            self.skip_while(|c| c == 0x30);
            let first = self.at;
            self.skip_while(|c| DIGITS.contains(&c));
            let digits = &self.text[first..self.at.min(first + 9)];
            let value = digits.iter().fold(0, |n, d| n * 10 + i32::from(d - 0x30));
            Token::Number(value, self.at - start)
        } else if is_space(c) {
            self.skip_while(is_space);
            Token::Space
        } else if c == u16::from(b'(') {
            let mut depth = 0usize;
            while let Some(c) = self.char() {
                self.at += 1;
                match u8::try_from(c) {
                    Ok(b'(') => depth += 1,
                    Ok(b')') => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    break;
                }
            }
            Token::Comment
        } else if c >= u16::from(b'A') {
            let len = self.skip_while(|c| c >= u16::from(b'A') && !is_space(c));
            let mut prefix = [0; 3];
            for (to, c) in prefix.iter_mut().zip(&self.text[start..self.at]) {
                *to = u8::try_from(*c).unwrap_or(0xFF).to_ascii_lowercase();
            }
            Token::Word(prefix, len)
        } else {
            self.at += 1;
            Token::Symbol(c as u8)
        }
    }

    /// Reads a number of exactly `digits` digits within `range`.
    fn number(&mut self, digits: usize, range: std::ops::RangeInclusive<i32>) -> Option<i32> {
        match self.peek() {
            Token::Number(n, len) if len == digits && range.contains(&n) => {
                self.next();
                Some(n)
            }
            _ => None,
        }
    }

    /// Reads the year of an ISO date: four digits, or a sign and six.
    fn iso_year(&mut self) -> Option<i32> {
        let start = self.at;
        let negative = self.skip(b'-');
        let year = if negative || self.skip(b'+') {
            // There is no year -000000.
            self.number(6, i32::from(negative)..=999_999)
        } else {
            self.number(4, 0..=9999)
        };
        if year.is_none() {
            self.at = start;
        }
        year.map(|year| if negative { -year } else { year })
    }

    fn peek(&mut self) -> Token {
        let at = self.at;
        let token = self.next();
        self.at = at;
        token
    }

    /// Skips `symbol` if it is next.
    fn skip(&mut self, symbol: u8) -> bool {
        let is = self.char() == Some(symbol.into());
        self.at += usize::from(is);
        is
    }
}

enum Keyword {
    /// 1 to 12.
    Month(i32),
    /// Hours to add to a 12-hour time.
    Half(i32),
    /// Hours from UTC.
    Zone(i32),
}

fn keyword(word: [u8; 3], len: usize) -> Option<Keyword> {
    const MONTHS: &[u8; 36] = b"janfebmaraprmayjunjulaugsepoctnovdec";
    if len >= 3 {
        if let Some(i) = MONTHS.chunks(3).position(|m| m == word) {
            return Some(Keyword::Month(i as i32 + 1));
        }
    }
    if len > 3 {
        return None;
    }
    Some(match &word {
        b"am\0" => Keyword::Half(0),
        b"pm\0" => Keyword::Half(12),
        b"z\0\0" | b"ut\0" | b"utc" | b"gmt" => Keyword::Zone(0),
        b"edt" => Keyword::Zone(-4),
        b"est" | b"cdt" => Keyword::Zone(-5),
        b"cst" | b"mdt" => Keyword::Zone(-6),
        b"mst" | b"pdt" => Keyword::Zone(-7),
        b"pst" => Keyword::Zone(-8),
        _ => return None,
    })
}

/// The parts of a time read so far: hour, minute, second, millisecond.
#[derive(Default)]
struct Time {
    parts: [i32; 4],
    len: usize,
    half: Option<i32>,
}

impl Time {
    fn add(&mut self, n: i32) -> Option<()> {
        *self.parts.get_mut(self.len)? = n;
        self.len += 1;
        Some(())
    }

    /// As `add`, for the last part: the rest are zero. Ignored when the time is full.
    fn add_last(&mut self, n: i32) {
        let _ = self.add(n);
        self.len = 4;
    }

    fn expects(&self, n: i32) -> bool {
        matches!((self.len, n), (1 | 2, 0..=59) | (3, 0..=999))
    }

    fn finish(self) -> Option<[i32; 4]> {
        let [mut hour, minute, second, ms] = self.parts;
        if let Some(half) = self.half {
            if hour > 12 {
                return None;
            }
            hour = hour % 12 + half;
        }
        let in_range = hour < 24 && minute < 60 && second < 60 && ms < 1000;
        (in_range || [hour, minute, second, ms] == [24, 0, 0, 0]).then_some([hour, minute, second, ms])
    }
}

/// The offset from UTC read so far.
#[derive(Default)]
struct Zone {
    negative: bool,
    hour: Option<i32>,
    minute: Option<i32>,
}

/// Year, month (1 to 12) and day from up to three numbers and a month's name.
fn date(numbers: &[i32], named: Option<i32>) -> Option<(i32, i32, i32)> {
    if numbers.is_empty() {
        return None;
    }
    let n = |i: usize| numbers.get(i).copied().unwrap_or(1);
    let is_day = |n: i32| (1..=31).contains(&n);
    let (year, month, day) = match named {
        None if is_day(n(0)) => (n(2), n(0), n(1)),
        None => (n(0), n(1), n(2)),
        Some(month) if is_day(n(0)) => (n(1), month, n(0)),
        Some(month) => (n(0), month, n(1)),
    };
    let year = match year {
        0..=49 => year + 2000,
        50..=99 => year + 1900,
        _ => year,
    };
    ((1..=12).contains(&month) && is_day(day)).then_some((year, month, day))
}

/// The time value of `text`, or `None` when it is no date.
pub(super) fn parse(text: &[u16], hooks: &dyn HostHooks) -> Option<i64> {
    let mut scanner = Scanner { text, at: 0 };
    let (mut numbers, mut month) = (Vec::with_capacity(3), None);
    let (mut time, mut zone) = (Time::default(), Zone::default());
    if let Some(year) = scanner.iso_year() {
        numbers.push(year);
        for range in [1..=12, 1..=31] {
            let Some(n) = scanner.skip(b'-').then(|| scanner.number(2, range)).flatten() else { break };
            numbers.push(n);
        }
    }
    let mut read_number = !numbers.is_empty();
    loop {
        match scanner.next() {
            Token::End => break,
            Token::Number(n, _) => {
                read_number = true;
                if scanner.skip(b':') {
                    if scanner.skip(b':') {
                        // `10::` is ten o'clock.
                        if time.len > 0 {
                            return None;
                        }
                        time.add(n)?;
                        time.add(0)?;
                    } else {
                        time.add(n)?;
                        scanner.skip(b'.');
                    }
                } else if scanner.skip(b'.') && time.expects(n) {
                    time.add(n)?;
                    let Token::Number(fraction, len) = scanner.next() else { return None };
                    let ms = match len {
                        1 => fraction * 100,
                        2 => fraction * 10,
                        3 => fraction,
                        _ => milliseconds(&text[scanner.at - len..scanner.at]),
                    };
                    time.add_last(ms);
                } else if zone.hour.is_some() && zone.minute.is_none() && (0..=59).contains(&n) {
                    zone.minute = Some(n);
                } else if time.expects(n) {
                    time.add_last(n);
                    let ends = match scanner.peek() {
                        Token::End | Token::Space | Token::Symbol(b'+' | b'-') => true,
                        Token::Word(word, len) => len == 1 && word[0] == b'z',
                        _ => false,
                    };
                    if !ends {
                        return None;
                    }
                } else {
                    if numbers.len() == 3 {
                        return None;
                    }
                    numbers.push(n);
                    scanner.skip(b'-');
                }
            }
            Token::Word(word, len) => match keyword(word, len) {
                Some(Keyword::Half(add)) if time.len > 0 => time.half = Some(add),
                Some(Keyword::Month(m)) => {
                    month = Some(m);
                    scanner.skip(b'-');
                }
                Some(Keyword::Zone(hours)) if read_number => {
                    zone = Zone { negative: hours < 0, hour: Some(hours.abs()), minute: Some(0) };
                }
                _ if read_number || matches!(scanner.peek(), Token::Number(..)) => return None,
                _ => {}
            },
            Token::Symbol(sign @ (b'+' | b'-')) if time.len > 0 || (zone.hour, zone.minute) == (Some(0), Some(0)) => {
                zone.negative = sign == b'-';
                read_number = true;
                let (n, len) = match scanner.peek() {
                    Token::Number(n, len) => {
                        scanner.next();
                        (n, len)
                    }
                    _ => (0, 0),
                };
                (zone.hour, zone.minute) = match len {
                    _ if scanner.peek() == Token::Symbol(b':') => (Some(n), None),
                    1 | 2 => (Some(n), Some(0)),
                    3 | 4 => (Some(n / 100), Some(n % 100)),
                    _ => return None,
                };
            }
            Token::Symbol(b'+' | b'-' | b')') if read_number => return None,
            Token::Symbol(_) | Token::Space | Token::Comment => {}
        }
    }

    let (year, month, day) = date(&numbers, month)?;
    let [hour, minute, second, ms] = time.finish()?;
    let local = make_date(
        make_day(year.into(), (month - 1).into(), day.into()),
        make_time(hour.into(), minute.into(), second.into(), ms.into()),
    );
    let value = match zone.hour {
        None => utc_t(local, hooks),
        Some(hours) => {
            // Up to nine digits of hours: V8 counts the seconds in 32 bits, and more than 30 bits of them (Chrome's small
            // integers) are no offset.
            let seconds = (hours as u32).wrapping_mul(3600).wrapping_add(zone.minute.unwrap_or(0) as u32 * 60);
            if seconds >= 1 << 30 {
                return None;
            }
            let offset = f64::from(seconds) * 1000.0;
            if zone.negative { local + offset } else { local - offset }
        }
    };
    let value = time_clip(value);
    value.is_finite().then_some(value as i64)
}

/// The first three of a fraction's digits.
fn milliseconds(digits: &[u16]) -> i32 {
    digits.iter().take(3).fold(0, |n, d| n * 10 + i32::from(d - 0x30))
}
