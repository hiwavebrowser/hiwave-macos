//! Whether a pattern is one: ECMA-262's grammar with its Annex B, and Chrome's words for what is wrong. Nothing here
//! recurses without a bound. What a pattern matches is the matcher's business.
use crate::Flags;
use std::collections::HashSet;

/// How deep classes nest with `v`; the matcher takes no more.
const DEEPEST: usize = 256;
const MOST_GROUPS: u32 = 32_767;
/// Chrome counts no further in `{n,m}`.
const MOST_TURNS: u32 = i32::MAX as u32;

const CLASS: &str = "Invalid character class";
const CLASS_CHARACTER: &str = "Invalid character in character class";
const CLASS_OPERATION: &str = "Invalid set operation in character class";
const CLASS_ORDER: &str = "Range out of order in character class";
const CLASS_STRINGS: &str = "Negated character class may contain strings";
const CLASS_UNTERMINATED: &str = "Unterminated character class";
const DECIMAL_ESCAPE: &str = "Invalid decimal escape";
const ESCAPE: &str = "Invalid escape";
const ESCAPE_AT_END: &str = "\\ at end of pattern";
const GROUP: &str = "Invalid group";
const GROUP_NAME: &str = "Invalid capture group name";
const GROUP_UNTERMINATED: &str = "Unterminated group";
const LONE_BRACKETS: &str = "Lone quantifier brackets";
const NOTHING_TO_REPEAT: &str = "Nothing to repeat";
const PROPERTY: &str = "Invalid property name";
const PROPERTY_IN_CLASS: &str = "Invalid property name in character class";
const UNICODE_ESCAPE: &str = "Invalid Unicode escape";

/// What a pattern has besides its matches.
#[derive(Debug, PartialEq, Eq)]
pub struct Checked {
    /// The capture groups.
    pub groups: u32,
    /// The named ones, in the order they open: the name and the group's number, from 1.
    pub names: Vec<(Vec<u16>, u32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Chrome's words.
    Syntax(&'static str),
    /// Chrome takes it, and this engine does not yet.
    NotBuilt,
}

impl From<&'static str> for Refused {
    fn from(text: &'static str) -> Self {
        Refused::Syntax(text)
    }
}

pub fn check(text: &[u16], flags: Flags) -> Result<Checked, Refused> {
    let mut c = Checker {
        text,
        at: 0,
        unicode: flags.unicode() || flags.unicode_sets(),
        sets: flags.unicode_sets(),
        in_pattern: 0,
        named: false,
        open: Vec::new(),
        outside: Names::default(),
        seen: HashSet::new(),
        asked: Vec::new(),
        found: Checked { groups: 0, names: Vec::new() },
    };
    c.survey();
    c.pattern()?;
    if c.asked.iter().any(|name| !c.seen.contains(name)) {
        return Err("Invalid named capture referenced".into());
    }
    Ok(c.found)
}

/// The names in the alternatives of a group: those that go with the place being read, and those that exclude it.
#[derive(Default)]
struct Names {
    here: Vec<u32>,
    before: Vec<u32>,
}

/// A group whose `)` is still to come.
struct Open {
    /// Its place in `Checked::names`.
    name: Option<usize>,
    /// Whether a quantifier may follow it.
    repeats: bool,
    names: Names,
}

/// One side of `&&`, `--` or a range, with `v`.
enum Operand {
    Character(u32),
    /// Whether it may contain strings, as the grammar sees it.
    Set(bool),
}

struct Checker<'a> {
    text: &'a [u16],
    at: usize,
    unicode: bool,
    sets: bool,
    /// Groups in the whole pattern, and whether one has a name.
    in_pattern: u32,
    named: bool,
    open: Vec<Open>,
    outside: Names,
    seen: HashSet<Vec<u16>>,
    asked: Vec<Vec<u16>>,
    found: Checked,
}

type Checking<T> = Result<T, Refused>;

/// The unit as ASCII, or 0xFF, which no pattern gives a meaning.
fn ascii(unit: u16) -> u8 {
    if unit < 128 {
        unit as u8
    } else {
        0xFF
    }
}

fn is_lead(unit: u16) -> bool {
    (0xD800..0xDC00).contains(&unit)
}

fn is_trail(unit: u16) -> bool {
    (0xDC00..0xE000).contains(&unit)
}

fn pair(lead: u16, trail: u16) -> u32 {
    0x1_0000 + ((u32::from(lead) - 0xD800) << 10) + (u32::from(trail) - 0xDC00)
}

impl Checker<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).map(|&unit| ascii(unit))
    }

    fn next(&mut self) -> Option<u16> {
        let unit = self.text.get(self.at).copied();
        self.at += usize::from(unit.is_some());
        unit
    }

    fn eat(&mut self, c: u8) -> bool {
        let there = self.peek() == Some(c);
        self.at += usize::from(there);
        there
    }

    fn eat_twice(&mut self, c: u8) -> bool {
        let there = self.peek() == Some(c) && self.text.get(self.at + 1) == Some(&u16::from(c));
        self.at += if there { 2 } else { 0 };
        there
    }

    /// The trail surrogate of a `unit` just read, as one character with it.
    fn whole(&mut self, unit: u16) -> u32 {
        match self.text.get(self.at) {
            Some(&trail) if is_lead(unit) && is_trail(trail) => {
                self.at += 1;
                pair(unit, trail)
            }
            _ => unit.into(),
        }
    }

    /// Counts the groups: an escape and `\k` depend on those still to come.
    fn survey(&mut self) {
        let mut classes = 0_usize;
        while let Some(unit) = self.next() {
            match ascii(unit) {
                b'\\' => self.at += 1,
                b'[' if classes == 0 || self.sets => classes += 1,
                b']' => classes = classes.saturating_sub(1),
                b'(' if classes == 0 => {
                    let named = self.text.get(self.at..self.at + 2) == Some(&[u16::from(b'?'), u16::from(b'<')])
                        && !matches!(self.text.get(self.at + 2).map(|&unit| ascii(unit)), Some(b'=' | b'!'));
                    self.named |= named;
                    self.in_pattern += u32::from(named || self.peek() != Some(b'?'));
                }
                _ => {}
            }
        }
        self.at = 0;
    }

    fn pattern(&mut self) -> Checking<()> {
        while let Some(unit) = self.next() {
            let repeats = match ascii(unit) {
                b'|' => {
                    let names = self.open.last_mut().map_or(&mut self.outside, |group| &mut group.names);
                    names.before.append(&mut names.here);
                    continue;
                }
                b'(' => {
                    self.group()?;
                    continue;
                }
                b'^' | b'$' => continue,
                b')' => self.close()?,
                b'*' | b'+' | b'?' => return Err(NOTHING_TO_REPEAT.into()),
                b'{' if self.turns().is_some() => return Err(NOTHING_TO_REPEAT.into()),
                b'{' | b'}' | b']' if self.unicode => return Err(LONE_BRACKETS.into()),
                b'[' if self.sets => {
                    self.class_of_sets(1)?;
                    true
                }
                b'[' => {
                    self.class()?;
                    true
                }
                b'\\' if matches!(self.peek(), Some(b'b' | b'B')) => {
                    self.at += 1;
                    continue;
                }
                b'\\' => {
                    self.escape()?;
                    true
                }
                _ => {
                    if self.unicode {
                        self.whole(unit);
                    }
                    true
                }
            };
            self.quantifier(repeats)?;
        }
        if self.open.is_empty() {
            Ok(())
        } else {
            Err(GROUP_UNTERMINATED.into())
        }
    }

    fn quantifier(&mut self, repeats: bool) -> Checking<()> {
        match self.peek() {
            Some(b'*' | b'+' | b'?') => self.at += 1,
            Some(b'{') => {
                self.at += 1;
                match self.turns() {
                    Some((least, most)) if least > most => {
                        return Err("numbers out of order in {} quantifier".into());
                    }
                    Some(_) => {}
                    None if self.unicode => return Err("Incomplete quantifier".into()),
                    None => {
                        self.at -= 1;
                        // A character of its own, which can be repeated in turn.
                        return Ok(());
                    }
                }
            }
            _ => return Ok(()),
        }
        if !repeats {
            return Err("Invalid quantifier".into());
        }
        self.eat(b'?');
        Ok(())
    }

    /// `n}`, `n,}` or `n,m}` after a `{`. If it is anything else, nothing is read.
    fn turns(&mut self) -> Option<(u32, u32)> {
        let start = self.at;
        let found = self.number().and_then(|least| {
            let most = if self.eat(b',') { self.number().unwrap_or(MOST_TURNS) } else { least };
            self.eat(b'}').then_some((least, most))
        });
        if found.is_none() {
            self.at = start;
        }
        found
    }

    fn number(&mut self) -> Option<u32> {
        let mut value = None;
        while let Some(digit @ b'0'..=b'9') = self.peek() {
            self.at += 1;
            let next = value.unwrap_or(0_u32).saturating_mul(10).saturating_add(u32::from(digit - b'0'));
            value = Some(next.min(MOST_TURNS));
        }
        value
    }

    /// What follows a `(`, up to the group's content.
    fn group(&mut self) -> Checking<()> {
        let (mut name, mut repeats) = (None, true);
        let captures = !self.eat(b'?');
        if !captures {
            match self.next().map(ascii) {
                Some(b':') => {}
                Some(b'=' | b'!') => repeats = !self.unicode,
                Some(b'<') if self.eat(b'=') || self.eat(b'!') => repeats = false,
                Some(b'<') => name = Some(self.name()?),
                Some(c @ (b'i' | b'm' | b's' | b'-')) => self.modifiers(c)?,
                _ => return Err(GROUP.into()),
            }
        }
        if captures || name.is_some() {
            if self.found.groups == MOST_GROUPS {
                return Err("Too many captures".into());
            }
            self.found.groups += 1;
        }
        let name = name.map(|name| {
            self.found.names.push((name, self.found.groups));
            self.found.names.len() - 1
        });
        self.open.push(Open { name, repeats, names: Names::default() });
        Ok(())
    }

    /// `ims-ims:`, whose first character `c` is.
    fn modifiers(&mut self, c: u8) -> Checking<()> {
        let (mut seen, mut dash, mut c) = (Vec::new(), false, Some(c));
        loop {
            match c {
                Some(b'-') if dash => return Err("Multiple dashes in flag group".into()),
                Some(b'-') => dash = true,
                Some(flag @ (b'i' | b'm' | b's')) if seen.contains(&flag) => {
                    return Err("Repeated flag in flag group".into());
                }
                Some(flag @ (b'i' | b'm' | b's')) => seen.push(flag),
                Some(b':') if seen.is_empty() => return Err("Invalid flag group".into()),
                Some(b':') => return Ok(()),
                _ => return Err(GROUP.into()),
            }
            c = self.next().map(ascii);
        }
    }

    /// A `)`. Two groups have one name only where at most one of them can take part in a match.
    fn close(&mut self) -> Checking<bool> {
        let Some(mut group) = self.open.pop() else {
            return Err("Unmatched ')'".into());
        };
        let outer = self.open.last_mut().map_or(&mut self.outside, |group| &mut group.names);
        outer.here.append(&mut group.names.before);
        outer.here.append(&mut group.names.here);
        if let Some(place) = group.name {
            let names = &self.found.names;
            let name = &names[place].0;
            if !self.seen.insert(name.clone()) {
                let same = |&other: &u32| names[other as usize].0 == *name;
                let around = self.open.iter().map(|group| &group.names).chain([&self.outside]);
                if around.flat_map(|names| &names.here).any(same) {
                    return Err("Duplicate capture group name".into());
                }
            }
            let outer = self.open.last_mut().map_or(&mut self.outside, |group| &mut group.names);
            outer.here.push(place as u32);
        }
        Ok(group.repeats)
    }

    /// The name after a `<`, with its `>`.
    fn name(&mut self) -> Checking<Vec<u16>> {
        let mut name = Vec::new();
        loop {
            let Some(unit) = self.next() else {
                return Err(GROUP_NAME.into());
            };
            let character = match ascii(unit) {
                b'>' if !name.is_empty() => return Ok(name),
                b'\\' if !self.eat(b'u') => return Err(GROUP_NAME.into()),
                b'\\' => self.unicode_escape(true).ok_or(UNICODE_ESCAPE)?,
                _ => self.whole(unit),
            };
            match char::from_u32(character) {
                Some(c) if regress::is_name_character(c, name.is_empty()) => {
                    name.extend_from_slice(c.encode_utf16(&mut [0; 2]));
                }
                _ => return Err(GROUP_NAME.into()),
            }
        }
    }

    /// `X..X` in braces, `XXXX` or a pair `XXXX\uXXXX`, after a `\u`. If it is anything else, nothing is read.
    fn unicode_escape(&mut self, braces: bool) -> Option<u32> {
        let start = self.at;
        if braces && self.eat(b'{') {
            let mut value = None;
            while let Some(digit) = self.peek().and_then(|c| char::from(c).to_digit(16)) {
                self.at += 1;
                value = Some(value.unwrap_or(0_u32).saturating_mul(16).saturating_add(digit));
            }
            let value = value.filter(|&value| value <= 0x10_FFFF && self.eat(b'}'));
            if value.is_none() {
                self.at = start;
            }
            return value;
        }
        let lead = self.hex(4)?;
        let after = self.at;
        if braces && (0xD800..0xDC00).contains(&lead) {
            if self.eat(b'\\') && self.eat(b'u') {
                if let Some(trail @ 0xDC00..=0xDFFF) = self.hex(4) {
                    return Some(pair(lead as u16, trail as u16));
                }
            }
            self.at = after;
        }
        Some(lead)
    }

    fn hex(&mut self, digits: usize) -> Option<u32> {
        let text = self.text.get(self.at..self.at + digits)?;
        let value = text.iter().try_fold(0, |value, &unit| Some(value * 16 + char::from(ascii(unit)).to_digit(16)?))?;
        self.at += digits;
        Some(value)
    }

    /// What follows a `\` outside a class, where it is no assertion.
    fn escape(&mut self) -> Checking<()> {
        match self.peek() {
            Some(b'1'..=b'9') => {
                if self.unicode && self.number().is_none_or(|group| group > self.in_pattern) {
                    return Err(ESCAPE.into());
                }
                Ok(())
            }
            Some(b'k') if self.unicode || self.named => {
                self.at += 1;
                if !self.eat(b'<') {
                    return Err("Invalid named reference".into());
                }
                let name = self.name()?;
                self.asked.push(name);
                Ok(())
            }
            Some(b'p' | b'P') if self.unicode => self.property(PROPERTY).map(|_| ()),
            Some(b'd' | b'D' | b's' | b'S' | b'w' | b'W') => {
                self.at += 1;
                Ok(())
            }
            Some(b'-') if self.unicode => Err(ESCAPE.into()),
            _ => self.character_escape(false).map(|_| ()),
        }
    }

    /// The character after a `\` that is no set, no reference and no assertion.
    fn character_escape(&mut self, in_class: bool) -> Checking<u32> {
        let Some(unit) = self.next() else {
            return Err(ESCAPE_AT_END.into());
        };
        let c = ascii(unit);
        let there = match c {
            b'0' if self.unicode => {
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(DECIMAL_ESCAPE.into());
                }
                Some(0)
            }
            b'1'..=b'7' if self.unicode => return Err(DECIMAL_ESCAPE.into()),
            b'0'..=b'7' => {
                let mut value = u32::from(c - b'0');
                for _ in 0..2 {
                    if let Some(digit @ b'0'..=b'7') = self.peek().filter(|_| value < 0o40) {
                        self.at += 1;
                        value = value * 8 + u32::from(digit - b'0');
                    }
                }
                Some(value)
            }
            b'c' => match self.peek() {
                Some(letter) if letter.is_ascii_alphabetic() => {
                    self.at += 1;
                    Some(u32::from(letter % 32))
                }
                _ if self.unicode => return Err(UNICODE_ESCAPE.into()),
                Some(c @ (b'0'..=b'9' | b'_')) if in_class => {
                    self.at += 1;
                    Some(u32::from(c % 32))
                }
                // The `\` is the character, and the `c` the next.
                _ => {
                    self.at -= 1;
                    return Ok(u32::from(b'\\'));
                }
            },
            b'x' => self.hex(2),
            b'u' => match self.unicode_escape(self.unicode) {
                None if self.unicode => return Err(UNICODE_ESCAPE.into()),
                value => value,
            },
            b'f' => Some(0x0C),
            b'n' => Some(0x0A),
            b'r' => Some(0x0D),
            b't' => Some(0x09),
            b'v' => Some(0x0B),
            b'k' if self.named => None,
            b'^' | b'$' | b'\\' | b'.' | b'*' | b'+' | b'?' | b'(' | b')' | b'[' | b']' | b'{' | b'}' | b'|' | b'/' => {
                Some(unit.into())
            }
            _ => None,
        };
        match there {
            Some(value) => Ok(value),
            None if self.unicode || (c == b'k' && self.named) => Err(ESCAPE.into()),
            None => Ok(unit.into()),
        }
    }

    /// `p{..}` or `P{..}` after a `\`: whether it is a property of strings.
    fn property(&mut self, wrong: &'static str) -> Checking<bool> {
        let positive = self.next().map(ascii) == Some(b'p');
        let mut text = String::new();
        if self.eat(b'{') {
            while let Some(c) = self.peek().filter(|&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'=') {
                self.at += 1;
                text.push(c.into());
            }
        }
        let (name, value) = text.split_once('=').map_or((&*text, None), |(name, value)| (name, Some(value)));
        match regress::property_kind(name, value) {
            Some(strings) if self.eat(b'}') && (!strings || (positive && self.sets)) => Ok(strings),
            _ => Err(wrong.into()),
        }
    }

    /// A class after its `[`, without `v`.
    fn class(&mut self) -> Checking<()> {
        self.eat(b'^');
        while !self.eat(b']') {
            let first = self.class_atom()?;
            if !self.eat(b'-') || self.peek() == Some(b']') {
                continue;
            }
            match (first, self.class_atom()?) {
                (Some(first), Some(last)) if first > last => return Err(CLASS_ORDER.into()),
                (Some(_), Some(_)) => {}
                _ if self.unicode => return Err(CLASS.into()),
                _ => {}
            }
        }
        Ok(())
    }

    /// A character, or None for a set.
    fn class_atom(&mut self) -> Checking<Option<u32>> {
        let Some(unit) = self.next() else {
            return Err(CLASS_UNTERMINATED.into());
        };
        match (ascii(unit), self.peek()) {
            (b'\\', Some(b'b')) => {
                self.at += 1;
                Ok(Some(8))
            }
            (b'\\', Some(b'-')) => {
                self.at += 1;
                Ok(Some(u32::from(b'-')))
            }
            (b'\\', Some(b'd' | b'D' | b's' | b'S' | b'w' | b'W')) => {
                self.at += 1;
                Ok(None)
            }
            (b'\\', Some(b'p' | b'P')) if self.unicode => self.property(PROPERTY_IN_CLASS).map(|_| None),
            (b'\\', _) => self.character_escape(true).map(Some),
            _ if self.unicode => Ok(Some(self.whole(unit))),
            _ => Ok(Some(unit.into())),
        }
    }

    /// A class after its `[`, with `v`: whether it may contain strings.
    fn class_of_sets(&mut self, depth: usize) -> Checking<bool> {
        if depth > DEEPEST {
            return Err(Refused::NotBuilt);
        }
        let negated = self.eat(b'^');
        let strings = self.operands(depth)?;
        if negated && strings {
            return Err(CLASS_STRINGS.into());
        }
        Ok(strings)
    }

    fn operands(&mut self, depth: usize) -> Checking<bool> {
        let (mut strings, mut first) = (false, true);
        while !self.eat(b']') {
            let operand = self.operand(depth)?;
            strings |= matches!(operand, Operand::Set(true));
            if std::mem::take(&mut first) {
                if let Some(sign) = [b'&', b'-'].into_iter().find(|&sign| self.eat_twice(sign)) {
                    return self.operation(sign, strings, depth);
                }
            }
            if self.peek() != Some(b'-') {
                continue;
            }
            self.dash()?;
            let Operand::Character(low) = operand else {
                return Err(CLASS.into());
            };
            match self.operand(depth)? {
                Operand::Character(high) if low > high => return Err(CLASS_ORDER.into()),
                Operand::Character(_) => {}
                Operand::Set(_) => return Err(CLASS.into()),
            }
            if self.peek() == Some(b'-') {
                self.dash()?;
                return Err(CLASS.into());
            }
        }
        Ok(strings)
    }

    /// A `-` that can only be a range's.
    fn dash(&mut self) -> Checking<()> {
        self.at += 1;
        match self.peek() {
            Some(b'-') => Err(CLASS_OPERATION.into()),
            Some(_) => Ok(()),
            None => Err(CLASS_UNTERMINATED.into()),
        }
    }

    /// The rest of a class of `&&` or of `--`, after the first of them.
    fn operation(&mut self, sign: u8, mut strings: bool, depth: usize) -> Checking<bool> {
        loop {
            if sign == b'&' && self.peek() == Some(sign) {
                return Err(CLASS_CHARACTER.into());
            }
            let operand = self.operand(depth)?;
            strings &= sign == b'-' || matches!(operand, Operand::Set(true));
            if self.eat(b']') {
                return Ok(strings);
            }
            if !self.eat_twice(sign) {
                return Err(if self.peek().is_some() { CLASS_OPERATION } else { CLASS_UNTERMINATED }.into());
            }
        }
    }

    fn operand(&mut self, depth: usize) -> Checking<Operand> {
        if self.eat(b'[') {
            return self.class_of_sets(depth + 1).map(Operand::Set);
        }
        if self.peek() == Some(b'\\') {
            match self.text.get(self.at + 1).map(|&unit| ascii(unit)) {
                Some(b'd' | b'D' | b's' | b'S' | b'w' | b'W') => {
                    self.at += 2;
                    return Ok(Operand::Set(false));
                }
                Some(b'p' | b'P') => {
                    self.at += 1;
                    return self.property(PROPERTY_IN_CLASS).map(Operand::Set);
                }
                Some(b'q') => {
                    self.at += 2;
                    return self.strings().map(Operand::Set);
                }
                _ => {}
            }
        }
        self.set_character().map(Operand::Character)
    }

    /// `{..|..}` after `\q`: whether one of them is not a single character.
    fn strings(&mut self) -> Checking<bool> {
        if !self.eat(b'{') {
            return Err(ESCAPE.into());
        }
        let (mut strings, mut length) = (false, 0_usize);
        loop {
            let end = self.eat(b'}');
            if end || self.eat(b'|') {
                strings |= length != 1;
                length = 0;
            } else {
                self.set_character()?;
                length += 1;
            }
            if end {
                return Ok(strings);
            }
        }
    }

    fn set_character(&mut self) -> Checking<u32> {
        const TWICE: &[u8] = b"&!#$%*+,.:;<=>?@^`~";
        let Some(unit) = self.next() else {
            return Err(CLASS_UNTERMINATED.into());
        };
        match (ascii(unit), self.peek()) {
            (b'\\', Some(b'b')) => {
                self.at += 1;
                Ok(8)
            }
            (b'\\', Some(c)) if b"&-!#%,:;<=>@`~".contains(&c) => {
                self.at += 1;
                Ok(c.into())
            }
            (b'\\', _) => self.character_escape(true),
            (b'(' | b')' | b'[' | b']' | b'{' | b'}' | b'/' | b'-' | b'|', _) => Err(CLASS_CHARACTER.into()),
            (c, next) if next == Some(c) && TWICE.contains(&c) => Err(CLASS_OPERATION.into()),
            _ => Ok(self.whole(unit)),
        }
    }
}
