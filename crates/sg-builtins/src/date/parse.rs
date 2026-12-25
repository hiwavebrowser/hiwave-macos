//! What `Date.parse` makes of a string.
//!
//! Rules found by probing Chrome 148; no source opened. Each was stated from Chrome's answers to systematic
//! variations and then held against its answers to millions of other strings, valid and not.
//!
//! **The standard's form**, `2024-01-05T03:04:05.678+01:00`: a year of four digits, or a sign and six (`-000000` is
//! none); then a month and a day of two digits each, which may be left out from the end; then `T` and a time. A date
//! alone is UTC and a time without a zone is local. The day may be up to 31 in every month. After a `T` nothing else
//! will do. If the text goes on in any other way after the date, the other rules read on from there.
//!
//! **Everything else** is a row of pieces, read once from left to right:
//! - A *number* is one of at most three of the date, unless it belongs to a time or an offset (below). A `.` and then
//!   a `-` directly after it only separate.
//! - A *word* is a run of letters, of any other character from `A` on, and of everything beyond ASCII that is not
//!   white space. Its first three letters name a month, whatever follows them; the last month named counts, and a `-`
//!   directly after it only separates. `AM` and `PM` count once there is a time, and `Z`, `UT`, `UTC`, `GMT`, `EST`,
//!   `EDT`, `CST`, `CDT`, `MST`, `MDT`, `PST` and `PDT` once there is any number. Every other word is passed over
//!   before the first number (but not when a digit follows directly) and makes the text invalid after it.
//! - A number before a `:` begins or continues a *time*, of an hour, a minute, a second and a millisecond. The last
//!   part has no `:` after it. A number too large for the part it would be is one of the date. `::` after the hour
//!   leaves the minute out. After a `.` come the thousandths, whatever part is next.
//! - `+` or `-` begins an *offset* when there is a time, or a zone that is UTC: `5`, `05`, `530`, `0530`, `5:30`.
//!   Elsewhere a sign is passed over before the first number and is invalid after it.
//! - What is in parentheses is passed over; the last may stay open. So is every character not named here. A NUL ends
//!   the text.
//!
//! **The date** is a day and a year when a month was named, a month, a day and a year otherwise; if the first number
//! cannot be a day or a month (1 to 31), the year comes first and the rest keep their order. What is missing is 1.
//! Years 0 to 49 are 2000 to 2049 and 50 to 99 are 1950 to 1999, so without a year it is 2001.
use super::calendar::{day_number, DAY};

/// A time read from text, in milliseconds since 1970 began: in UTC, or on the local clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Parsed {
    pub ms: i64,
    pub local: bool,
}

/// `None` for text that is no date. A result may still be further away than a `Date` can hold.
pub(super) fn parse(text: &[u16]) -> Option<Parsed> {
    let text = text.split(|unit| *unit == 0).next().unwrap_or_default();
    let mut reader = Reader { text, at: 0 };
    let mut pieces = Pieces::default();
    match reader.standard_date() {
        // `-000000` is passed over.
        StandardDate::None | StandardDate::MinusZero => {}
        StandardDate::Date { numbers, given } => {
            let [year, month, day] = numbers;
            if reader.next().is_none() {
                return assemble(year, month, day, 0, false);
            }
            if reader.eat_letter(b't') {
                let (time, local) = reader.standard_time()?;
                return assemble(year, month, day, time, local);
            }
            if given < 3 {
                reader.eat(b'-');
            }
            pieces.numbers = numbers;
            pieces.count = given;
            pieces.started = true;
        }
    }
    while let Some(unit) = reader.next() {
        if is_digit(unit) {
            pieces.number(&mut reader)?;
        } else if is_word(unit) {
            pieces.word(&mut reader)?;
        } else if unit == u16::from(b'(') {
            reader.comment();
        } else if unit == u16::from(b'+') || unit == u16::from(b'-') {
            pieces.sign(&mut reader)?;
        } else if unit == u16::from(b')') && pieces.started {
            return None;
        } else {
            reader.at += 1;
        }
    }
    pieces.date()
}

/// The date's day and time as one number; `None` when it is out of a `Date`'s reach whatever its offset.
fn assemble(year: i64, month: i64, day: i64, time: i64, local: bool) -> Option<Parsed> {
    // An offset can be decades (see `Offset`), so a year just outside may come back in.
    (year.abs() < 300_000).then(|| Parsed { ms: day_number(year, month, day) * DAY + time, local })
}

fn is_digit(unit: u16) -> bool {
    (u16::from(b'0')..=u16::from(b'9')).contains(&unit)
}

fn is_space(unit: u16) -> bool {
    // U+2028 and U+2029 are white space elsewhere in the language and not here.
    matches!(unit, 9..=13 | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x202f | 0x205f | 0x3000 | 0xfeff)
}

fn is_word(unit: u16) -> bool {
    unit >= u16::from(b'A') && !is_space(unit)
}

/// The value of a run of digits: of its first nine, after the zeros it begins with.
fn value(digits: &[u16]) -> i64 {
    let digits = &digits[digits.iter().take_while(|d| **d == u16::from(b'0')).count()..];
    digits.iter().take(9).fold(0, |value, digit| value * 10 + i64::from(digit - u16::from(b'0')))
}

/// The digits after a point as thousandths. Of more than nine digits Chrome takes the value of nine as [`value`] reads
/// them, so that zeros right after the point are lost: `.0181000390` is 181 thousandths.
fn thousandths(digits: &[u16]) -> i64 {
    let (value, places) = (value(digits), digits.len().min(9) as u32);
    if places <= 3 {
        value * 10_i64.pow(3 - places)
    } else {
        value / 10_i64.pow(places - 3)
    }
}

enum StandardDate {
    None,
    /// `-000000`, which is no year.
    MinusZero,
    /// The first `given` of a year, a month and a day; the rest are 1.
    Date {
        numbers: [i64; 3],
        given: usize,
    },
}

struct Reader<'a> {
    text: &'a [u16],
    at: usize,
}

impl<'a> Reader<'a> {
    fn next(&self) -> Option<u16> {
        self.text.get(self.at).copied()
    }

    fn at_digit(&self) -> bool {
        self.next().is_some_and(is_digit)
    }

    fn eat(&mut self, character: u8) -> bool {
        let found = self.next() == Some(u16::from(character));
        self.at += usize::from(found);
        found
    }

    /// `letter`, a small one, or its capital.
    fn eat_letter(&mut self, letter: u8) -> bool {
        self.eat(letter) || self.eat(letter.to_ascii_uppercase())
    }

    fn run(&mut self, belongs: impl Fn(u16) -> bool) -> &'a [u16] {
        let rest = self.text.get(self.at..).unwrap_or_default();
        let run = &rest[..rest.iter().take_while(|unit| belongs(**unit)).count()];
        self.at += run.len();
        run
    }

    fn digits(&mut self) -> &'a [u16] {
        self.run(is_digit)
    }

    /// A number of exactly `length` digits, up to `most`.
    fn exactly(&mut self, length: usize, most: i64) -> Option<i64> {
        let digits = self.digits();
        (digits.len() == length && value(digits) <= most).then(|| value(digits))
    }

    fn standard_date(&mut self) -> StandardDate {
        let negative = self.eat(b'-');
        let signed = negative || self.eat(b'+');
        let Some(year) = self.exactly(if signed { 6 } else { 4 }, 999_999) else {
            self.at = 0;
            return StandardDate::None;
        };
        if negative && year == 0 {
            return StandardDate::MinusZero;
        }
        let mut numbers = [if negative { -year } else { year }, 1, 1];
        let mut given = 1;
        for most in [12, 31] {
            let before = self.at;
            match self.eat(b'-').then(|| self.exactly(2, most)).flatten() {
                Some(number) if number > 0 => numbers[given] = number,
                _ => {
                    self.at = before;
                    break;
                }
            }
            given += 1;
        }
        StandardDate::Date { numbers, given }
    }

    /// What must follow the standard form's `T`, to the end of the text: the time in milliseconds, less its offset,
    /// and whether it is local.
    fn standard_time(&mut self) -> Option<(i64, bool)> {
        let hour = self.exactly(2, 24)?;
        let minute = self.eat(b':').then(|| self.exactly(2, 59))??;
        let second = if self.eat(b':') { Some(self.exactly(2, 59)?) } else { None };
        let mut ms = 0;
        if second.is_some() && self.eat(b'.') {
            let digits = self.digits();
            if digits.is_empty() {
                return None;
            }
            ms = thousandths(digits);
        }
        let time = clock([hour, minute, second.unwrap_or(0), ms])?;
        let (mut offset, mut local) = (0, false);
        let sign = if self.eat(b'+') {
            1
        } else if self.eat(b'-') {
            -1
        } else {
            0
        };
        if sign != 0 {
            let digits = self.digits();
            let (hours, minutes) = match digits.len() {
                2 => (value(digits), self.eat(b':').then(|| self.exactly(2, 59))??),
                4 => (value(digits) / 100, value(digits) % 100),
                _ => return None,
            };
            if hours > 23 || minutes > 59 {
                return None;
            }
            offset = sign * (hours * 60 + minutes) * 60_000;
        } else {
            local = !self.eat_letter(b'z');
        }
        self.next().is_none().then_some((time - offset, local))
    }

    /// From a `(` to the `)` that closes it, or to the end.
    fn comment(&mut self) {
        let mut open = 0_usize;
        while let Some(unit) = self.next() {
            self.at += 1;
            if unit == u16::from(b'(') {
                open += 1;
            } else if unit == u16::from(b')') {
                open -= 1;
                if open == 0 {
                    return;
                }
            }
        }
    }
}

/// The milliseconds of an hour, a minute, a second and thousandths; 24:00 is the end of the day and nothing is after it.
fn clock([hour, minute, second, ms]: [i64; 4]) -> Option<i64> {
    let time = ((hour * 60 + minute) * 60 + second) * 1000 + ms;
    (hour < 24 || time == DAY).then_some(time)
}

/// What the text has given so far.
#[derive(Default)]
struct Pieces {
    /// Whether there was a number.
    started: bool,
    numbers: [i64; 3],
    count: usize,
    /// The month a word named, 1 to 12.
    month: Option<i64>,
    /// The parts of the time so far, and whether another is to come.
    time: [i64; 4],
    parts: usize,
    open: bool,
    afternoon: Option<bool>,
    offset: Option<Offset>,
}

/// How far local time is ahead of UTC.
#[derive(Clone, Copy)]
struct Offset {
    behind: bool,
    hours: i64,
    minutes: i64,
    /// After `5:`, until a number under 60 comes.
    minutes_to_come: bool,
}

/// Chrome counts an offset in seconds in 32 bits, of which it uses 30.
const SECONDS_WRAP: i64 = 1 << 32;
const SECONDS_END: i64 = 1 << 30;

const MONTHS: [&[u8; 3]; 12] = [b"jan", b"feb", b"mar", b"apr", b"may", b"jun", b"jul", b"aug", b"sep", b"oct", b"nov", b"dec"];

/// The zones a word can name, with their hours behind UTC.
const ZONES: [(&[u8], i64); 12] = [
    (b"z", 0),
    (b"ut", 0),
    (b"utc", 0),
    (b"gmt", 0),
    (b"est", 5),
    (b"edt", 4),
    (b"cst", 6),
    (b"cdt", 5),
    (b"mst", 7),
    (b"mdt", 6),
    (b"pst", 8),
    (b"pdt", 7),
];

/// Whether `word` is `name`, which is in small letters, in either case.
fn spells(word: &[u16], name: &[u8]) -> bool {
    word.len() == name.len()
        && word.iter().zip(name).all(|(unit, letter)| *unit == u16::from(*letter) || *unit == u16::from(letter.to_ascii_uppercase()))
}

impl Pieces {
    /// Whether `value` can be the next part of the time. Whether the hour is one is asked at the end.
    fn fits(&self, value: i64) -> bool {
        match self.parts {
            0 => true,
            1 | 2 => value < 60,
            3 => value < 1000,
            _ => false,
        }
    }

    fn part(&mut self, value: i64) -> Option<()> {
        *self.time.get_mut(self.parts)? = value;
        self.parts += 1;
        Some(())
    }

    fn number(&mut self, reader: &mut Reader) -> Option<()> {
        let number = value(reader.digits());
        self.started = true;
        if reader.eat(b':') {
            if (self.parts > 0 && !self.open) || !self.fits(number) {
                return None;
            }
            self.part(number)?;
            self.open = self.parts < 4;
            if reader.eat(b':') {
                if self.parts > 1 {
                    return None;
                }
                self.part(0)?;
            }
            return Some(());
        }
        if self.open && self.fits(number) && reader.eat(b'.') {
            self.part(number)?;
            self.open = false;
            let digits = reader.digits();
            if digits.is_empty() {
                return None;
            }
            // `3:04.05` gives 50 thousandths to the seconds. There is no fifth part.
            let after = thousandths(digits);
            if self.parts < 4 {
                return if self.fits(after) { self.part(after) } else { None };
            }
            return Some(());
        }
        if let Some(offset) = self.offset.as_mut().filter(|offset| offset.minutes_to_come && number < 60) {
            offset.minutes = number;
            offset.minutes_to_come = false;
            return Some(());
        }
        if self.open && self.fits(number) {
            self.part(number)?;
            self.open = false;
            // Unlike after the numbers of a date, not everything that separates may follow directly.
            let follows = |unit: u16| is_space(unit) || [b'+', b'-', b'Z', b'z'].iter().any(|c| unit == u16::from(*c));
            return reader.next().is_none_or(follows).then_some(());
        }
        *self.numbers.get_mut(self.count)? = number;
        self.count += 1;
        reader.eat(b'.');
        reader.eat(b'-');
        Some(())
    }

    fn word(&mut self, reader: &mut Reader) -> Option<()> {
        let word = reader.run(is_word);
        if let Some(month) = word.get(..3).and_then(|three| MONTHS.iter().position(|name| spells(three, *name))) {
            self.month = Some(month as i64 + 1);
            reader.eat(b'-');
        } else if self.parts > 0 && (spells(word, b"am") || spells(word, b"pm")) {
            self.afternoon = Some(spells(word, b"pm"));
        } else if !self.started {
            return (!reader.at_digit()).then_some(());
        } else {
            let (_, hours) = ZONES.iter().find(|(name, _)| spells(word, name))?;
            self.offset = Some(Offset { behind: true, hours: *hours, minutes: 0, minutes_to_come: false });
        }
        Some(())
    }

    fn sign(&mut self, reader: &mut Reader) -> Option<()> {
        let at_utc = self.offset.is_some_and(|offset| offset.hours == 0 && offset.minutes == 0 && !offset.minutes_to_come);
        let behind = reader.eat(b'-');
        if !behind {
            reader.eat(b'+');
        }
        if self.parts == 0 && !at_utc {
            return (!self.started).then_some(());
        }
        let digits = reader.digits();
        let number = value(digits);
        let mut offset = Offset { behind, hours: number, minutes: 0, minutes_to_come: false };
        if reader.eat(b':') {
            offset.minutes_to_come = true;
        } else {
            match digits.len() {
                1 | 2 => {}
                3 | 4 => (offset.hours, offset.minutes) = (number / 100, number % 100),
                _ => return None,
            }
        }
        self.started = true;
        self.offset = Some(offset);
        Some(())
    }

    fn date(mut self) -> Option<Parsed> {
        if self.count == 0 {
            return None;
        }
        self.numbers[self.count..].fill(1);
        let [first, second, third] = self.numbers;
        let year_first = !(1..=31).contains(&first);
        let (year, month, day) = match self.month {
            Some(month) if year_first => (first, month, second),
            Some(month) => (second, month, first),
            None if year_first => (first, second, third),
            None => (third, first, second),
        };
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        let year = match year {
            0..=49 => year + 2000,
            50..=99 => year + 1900,
            _ => year,
        };
        if let Some(afternoon) = self.afternoon {
            if self.time[0] > 12 {
                return None;
            }
            self.time[0] = self.time[0] % 12 + if afternoon { 12 } else { 0 };
        }
        let mut time = clock(self.time)?;
        if let Some(offset) = self.offset {
            let seconds = (offset.hours * 3600 + offset.minutes * 60) % SECONDS_WRAP;
            if seconds >= SECONDS_END {
                return None;
            }
            let ahead = if offset.behind { -seconds } else { seconds };
            time -= ahead * 1000;
        }
        assemble(year, month, day, time, self.offset.is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Option<Parsed> {
        parse(&text.encode_utf16().collect::<Vec<u16>>())
    }

    const TWENTY_24: i64 = 1_704_412_800_000; // 2024-01-05

    #[test]
    fn a_date_alone_is_utc_in_the_standard_form_only() {
        assert_eq!(read("2024-01-05"), Some(Parsed { ms: TWENTY_24, local: false }));
        for text in ["2024-1-5", "1/5/2024", "5 Jan 2024", "Jan 5, 2024", " 2024-01-05", "2024-01-05,", "(a (b)) Friday, 5-January-24 (c"] {
            assert_eq!(read(text), Some(Parsed { ms: TWENTY_24, local: true }), "{text}");
        }
    }

    #[test]
    fn no_text_makes_it_panic() {
        // Every sequence of up to four of these pieces.
        let pieces = [
            "9",
            "999999999999",
            "13",
            "2024",
            "Jan",
            "PM",
            "Z",
            "EST",
            ":",
            "::",
            ".",
            "-",
            "+",
            " ",
            "(",
            ")",
            "-000000",
            "+275760",
            "T",
            "\0",
            "\u{ffff}",
        ];
        for mut n in 0..pieces.len().pow(4) {
            let mut text = String::new();
            for _ in 0..4 {
                text += pieces[n % pieces.len()];
                n /= pieces.len();
            }
            read(&text);
        }
    }
}
