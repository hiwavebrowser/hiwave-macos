//! `JSON`.
//!
//! Neither direction recurses: a text or a value nested a million deep takes memory, not stack. What is open at a
//! moment is kept in an array on the heap, so the registers in use do not grow with the depth either.
//!
//! `parse` has one way through and some shortcuts on it ([`read`]'s `FAST`). `stringify` first tries a pass that only
//! reads ([`plain`]), and starts again with the general one ([`Writer`]) when that meets anything a program could
//! notice. `tests` holds the short ways against the long ones.
use crate::{absent, built, element, global, kept, length_of, members, Out};
use sg_vm::{intrinsic, names, number_to_string, string_to_number, Args, Attrs, Class, ErrorKind, Halt, Key, Kind, Local, Scope, Store, Word};
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use reading::Reading;

/// How deep a reviver is taken, and how deep `stringify` goes into a value that is not plain data. Chrome's limits are
/// of this size and depend on its stack; past them the answer is a `RangeError` there as here.
const REVIVE_DEPTH: usize = 3000;
const STRINGIFY_DEPTH: usize = 5000;
/// The longest string there can be in V8.
const MAX_LENGTH: usize = (1 << 29) - 24;
/// Code units passed over between two looks at the budget, and how many of them take one unit of it.
const CHUNK: usize = 4096;
const UNITS_PER_CHARGE: usize = 16;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let json = cx.object()?;
    let functions =
        [built("parse", 2, parse::<S>), built("stringify", 3, stringify::<S>), built("rawJSON", 1, raw_json::<S>), built("isRawJSON", 1, is_raw_json::<S>)];
    members(&cx, json, &functions)?;
    cx.define(json, Key::TO_STRING_TAG, cx.string("JSON")?, Attrs::CONFIGURABLE)?;
    global(&cx, "JSON", json)
}

fn parse<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = cx.to_units(args.get(0))?;
    let reviver = args.get(1);
    if !cx.is_callable(reviver) {
        return read::<true, S>(cx, &text, None);
    }
    let mut log = Log::new(cx.array()?);
    let value = read::<true, S>(cx, &text, Some(&mut log))?;
    revive(cx, reviver, &text, &log, value)
}

fn stringify<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    write::<true, S>(cx, args.get(0), args.get(1), args.get(2))
}

/// `JSON.rawJSON`: an object that `stringify` writes as the text it was made from. The text is one primitive, from its
/// first unit to its last.
fn raw_json<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let string = cx.to_string(args.get(0))?;
    let text = cx.units(string);
    let mut r = Reader::new(cx, &text);
    match r.start() {
        b'"' => {
            r.at += 1;
            r.string::<true>()?;
        }
        b'-' | b'0'..=b'9' => {
            r.number::<true>()?;
        }
        b't' => r.word("true")?,
        b'f' => r.word("false")?,
        b'n' => r.word("null")?,
        _ if !text.is_empty() => return Err(r.unexpected()),
        _ => {}
    }
    if text.is_empty() || r.at < text.len() {
        return Err(cx.error(ErrorKind::Syntax, "Invalid value for JSON.rawJSON"));
    }
    let raw = cx.object_with(cx.null(), Class::RawJson, 0)?;
    cx.define(raw, cx.key(RAW_JSON)?, string, Attrs::ENUMERABLE)?;
    cx.prevent_extensions(raw);
    Ok(raw)
}

fn is_raw_json<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(is_object_of(cx, args.get(0), Class::RawJson)))
}

// ---- what both directions use ----

/// The property that has the text of `JSON.rawJSON`'s object.
const RAW_JSON: &str = "rawJSON";

/// A register to be assigned to. What it holds first does not matter.
fn register<'s, S: Store>(cx: &'s Scope<'_, S>) -> Out<'s> {
    cx.proto(cx.at(intrinsic::OBJECT_PROTO))
}

fn push(out: &mut Vec<u16>, text: &str) {
    out.extend(text.encode_utf16());
}

fn is(unit: Option<u16>, c: u8) -> bool {
    unit == Some(u16::from(c))
}

/// Throws a new error of `kind`. The message is code units, since it can quote half of a surrogate pair. Without one,
/// a program that reads it stops.
#[cold]
fn throw<S: Store>(outer: &Scope<'_, S>, kind: ErrorKind, message: Option<&[u16]>) -> Halt {
    let cx = outer.child();
    let made = || -> Result<Halt, Halt> {
        let at = ErrorKind::ALL.iter().position(|k| *k == kind).unwrap_or(0);
        let error = cx.error_object(cx.at(intrinsic::ERROR_PROTO + at))?;
        match message {
            Some(message) => cx.define(error, names::MESSAGE, cx.string_units(message)?, Attrs::HIDDEN)?,
            None => absent(&cx, error, &["message"])?,
        }
        Ok(cx.throw(error))
    };
    made().unwrap_or_else(|halt| halt)
}

fn too_deep<S: Store>(cx: &Scope<'_, S>) -> Halt {
    cx.range_error("Maximum call stack size exceeded")
}

/// An object or an array under way, by the keys it had when it was come to.
struct Level {
    /// Its own key in what holds it.
    key: Key,
    keys: Keys,
    at: u64,
}

enum Keys {
    /// The indices below this.
    Below(u64),
    These(Rc<[Key]>),
}

impl Level {
    fn next<S: Store>(&mut self, cx: &Scope<'_, S>) -> Result<Option<Key>, Halt> {
        let key = match &self.keys {
            Keys::Below(length) if self.at < *length => Some(element(cx, self.at)?),
            Keys::Below(_) => None,
            Keys::These(keys) => keys.get(self.at as usize).copied(),
        };
        self.at += 1;
        Ok(key)
    }
}

/// `EnumerableOwnProperties(object, key)`.
fn enumerable<S: Store>(cx: &Scope<'_, S>, object: Local) -> Result<Rc<[Key]>, Halt> {
    let mut names = Vec::new();
    for key in cx.own_keys(object)? {
        cx.charge(1)?;
        let each = cx.child();
        if !matches!(key, Key::Symbol(_)) && matches!(each.own(object, key)?, Some((attrs, ..)) if attrs.enumerable()) {
            names.push(key);
        }
    }
    Ok(names.into())
}

// ---- parse ----

/// What is wrong with a text, in V8's words. Its place follows.
mod fault {
    pub const NAME: &str = "Expected property name or '}'";
    pub const QUOTED_NAME: &str = "Expected double-quoted property name";
    pub const COLON: &str = "Expected ':' after property name";
    pub const COMMA_OR_BRACE: &str = "Expected ',' or '}' after property value";
    pub const COMMA_OR_BRACKET: &str = "Expected ',' or ']' after array element";
    pub const REST: &str = "Unexpected non-whitespace character after JSON";
    pub const NUMBER: &str = "Unexpected number";
    pub const STRING: &str = "Unexpected string";
    pub const MINUS: &str = "No number after minus sign";
    pub const FRACTION: &str = "Unterminated fractional number";
    pub const EXPONENT: &str = "Exponent part is missing a number";
    pub const UNTERMINATED: &str = "Unterminated string";
    pub const CONTROL: &str = "Bad control character in string literal";
    pub const ESCAPE: &str = "Bad escaped character";
    pub const UNICODE: &str = "Bad Unicode escape";
}

/// A key the text has had, where it stands there, and which one came after it the last time.
struct Seen {
    text: Range<usize>,
    key: Key,
    then: usize,
}

/// How many keys are remembered.
const REMEMBERED: usize = 64;

struct Reader<'a, 'v, 't, S: Store> {
    cx: &'a Scope<'v, S>,
    text: &'t [u16],
    at: usize,
    /// The last string, where it is not a piece of the text.
    decoded: Vec<u16>,
    digits: String,
    seen: Vec<Seen>,
    /// The key before this one, by its place in `seen`.
    last: Option<usize>,
}

impl<'a, 'v, 't, S: Store> Reader<'a, 'v, 't, S> {
    fn new(cx: &'a Scope<'v, S>, text: &'t [u16]) -> Self {
        Reader { cx, text, at: 0, decoded: Vec::new(), digits: String::new(), seen: Vec::new(), last: None }
    }

    /// What a value here begins with: 0 when it is no ASCII character, or the end.
    fn start(&self) -> u8 {
        self.peek().and_then(|u| u8::try_from(u).ok()).unwrap_or(0)
    }

    fn peek(&self) -> Option<u16> {
        self.text.get(self.at).copied()
    }

    fn digit(&self) -> bool {
        self.peek().is_some_and(|u| (48..58).contains(&u))
    }

    fn eat(&mut self, c: u8) -> bool {
        let there = is(self.peek(), c);
        self.at += usize::from(there);
        there
    }

    /// Goes on to the first unit that `stops`, or to the end.
    fn run(&mut self, stops: impl Fn(u16) -> bool) -> Result<(), Halt> {
        loop {
            let rest = &self.text[self.at..];
            let part = &rest[..rest.len().min(CHUNK)];
            let found = part.iter().position(|u| stops(*u));
            let passed = found.unwrap_or(part.len());
            self.at += passed;
            self.cx.charge((passed / UNITS_PER_CHARGE) as u32)?;
            if found.is_some() || part.is_empty() {
                return Ok(());
            }
        }
    }

    fn space(&mut self) -> Result<(), Halt> {
        let space = |u: u16| matches!(u, 9 | 10 | 13 | 32);
        if self.peek().is_some_and(space) {
            self.run(|u| !space(u))?;
        }
        Ok(())
    }

    /// Throws what is wrong here, with the place. A line ends at LF, at CR and at CR LF once.
    #[cold]
    fn fault(&self, what: &str) -> Halt {
        let (mut line, mut start) = (1, 0);
        for (i, u) in self.text[..self.at].iter().enumerate() {
            if i % CHUNK == 0 {
                if let Err(halt) = self.cx.charge((CHUNK / UNITS_PER_CHARGE) as u32) {
                    return halt;
                }
            }
            if *u == 10 || *u == 13 && !is(self.text.get(i + 1).copied(), b'\n') {
                (line, start) = (line + 1, i + 1);
            }
        }
        let mut message = Vec::new();
        let place = if what == fault::REST { "" } else { " in JSON" };
        push(&mut message, &format!("{what}{place} at position {} (line {line} column {})", self.at, self.at - start + 1));
        throw(self.cx, ErrorKind::Syntax, Some(&message))
    }

    /// Throws for a unit that begins no value, or that does not go on with the word before it: with the unit and the
    /// text around it.
    #[cold]
    fn unexpected(&self) -> Halt {
        /// The units shown on each side of the place when the text is too long to be shown whole.
        const AROUND: usize = 10;
        let (text, at) = (self.text, self.at);
        let mut message = Vec::new();
        let Some(unit) = self.peek() else {
            push(&mut message, "Unexpected end of JSON input");
            return throw(self.cx, ErrorKind::Syntax, Some(&message));
        };
        if self.digit() || is(Some(unit), b'-') {
            return self.fault(fault::NUMBER);
        }
        if is(Some(unit), b'"') {
            return self.fault(fault::STRING);
        }
        // The texts that values which are no JSON turn into have a message without the unit.
        let known = ["undefined", "NaN", "Infinity", "[object Object]"].iter().any(|s| s.encode_utf16().eq(text.iter().copied()));
        if !known {
            push(&mut message, "Unexpected token '");
            message.push(unit);
            push(&mut message, "', ");
        }
        let whole = text.len() <= 2 * AROUND;
        let from = if whole || at < AROUND { 0 } else { at - AROUND };
        let to = if whole { text.len() } else { text.len().min(at + AROUND) };
        push(&mut message, if whole || at < AROUND { "\"" } else { "...\"" });
        message.extend(&text[from..to]);
        push(&mut message, if to == text.len() { "\" is not valid JSON" } else { "\"... is not valid JSON" });
        throw(self.cx, ErrorKind::Syntax, Some(&message))
    }

    fn word(&mut self, word: &str) -> Result<(), Halt> {
        for c in word.bytes() {
            if !self.eat(c) {
                return Err(self.unexpected());
            }
        }
        Ok(())
    }

    fn digits(&mut self, or: &str) -> Result<(), Halt> {
        if !self.digit() {
            return Err(self.fault(or));
        }
        self.run(|u| !(48..58).contains(&u))
    }

    fn number<const FAST: bool>(&mut self) -> Result<f64, Halt> {
        let start = self.at;
        let negative = self.eat(b'-');
        if negative && !self.digit() {
            return Err(self.fault(fault::MINUS));
        }
        if self.eat(b'0') {
            if self.digit() {
                return Err(self.fault(fault::NUMBER));
            }
        } else {
            self.digits(fault::NUMBER)?;
        }
        let whole = &self.text[start + usize::from(negative)..self.at];
        let more = matches!(self.peek(), Some(u) if u == u16::from(b'.') || u | 32 == u16::from(b'e'));
        // Nine digits are exact in an `i32`, and it in a double.
        if FAST && !more && whole.len() <= 9 {
            let n = whole.iter().fold(0, |n, u| n * 10 + (i32::from(*u) - 48));
            return Ok(if negative { -f64::from(n) } else { f64::from(n) });
        }
        if self.eat(b'.') {
            self.digits(fault::FRACTION)?;
        }
        if self.eat(b'e') || self.eat(b'E') {
            if !self.eat(b'-') {
                self.eat(b'+');
            }
            self.digits(fault::EXPONENT)?;
        }
        let text = &self.text[start..self.at];
        if FAST {
            // What was read is ASCII and has the form Rust reads, to the nearest double as the language asks.
            self.digits.clear();
            self.digits.extend(text.iter().map(|u| char::from(*u as u8)));
            if let Ok(d) = self.digits.parse() {
                return Ok(d);
            }
        }
        Ok(string_to_number(text))
    }

    /// Reads the string whose opening quote was just passed. `Some` is where it stands in the text as it is; `None`
    /// means that it is in `decoded`.
    fn string<const FAST: bool>(&mut self) -> Result<Option<Range<usize>>, Halt> {
        let start = self.at;
        self.decoded.clear();
        loop {
            let from = self.at;
            self.run(|u| u < 32 || u == u16::from(b'"') || u == u16::from(b'\\'))?;
            if self.eat(b'"') {
                if FAST && from == start {
                    return Ok(Some(start..self.at - 1));
                }
                self.decoded.extend(&self.text[from..self.at - 1]);
                return Ok(None);
            }
            self.decoded.extend(&self.text[from..self.at]);
            if !self.eat(b'\\') {
                return Err(self.fault(if self.at == self.text.len() { fault::UNTERMINATED } else { fault::CONTROL }));
            }
            let unit = self.escape()?;
            self.decoded.push(unit);
        }
    }

    /// What follows a backslash.
    fn escape(&mut self) -> Result<u16, Halt> {
        self.cx.charge(1)?;
        let Some(unit) = self.peek() else { return Err(self.unexpected()) };
        let plain = match u8::try_from(unit).unwrap_or(0) {
            c @ (b'"' | b'\\' | b'/') => c,
            b'b' => 8,
            b'f' => 12,
            b'n' => 10,
            b'r' => 13,
            b't' => 9,
            b'u' => {
                self.at += 1;
                let mut value = 0;
                for _ in 0..4 {
                    let digit = self.peek().and_then(|u| char::from_u32(u.into())).and_then(|c| c.to_digit(16));
                    let Some(digit) = digit else { return Err(self.fault(fault::UNICODE)) };
                    value = (value << 4) | digit as u16;
                    self.at += 1;
                }
                return Ok(value);
            }
            // V8 has a message for its place only up to U+00FF.
            _ if unit > 0xFF => return Err(self.unexpected()),
            _ => return Err(self.fault(fault::ESCAPE)),
        };
        self.at += 1;
        Ok(plain.into())
    }

    /// A property's name and the colon after it. A key like the one that came next the last time is taken for it
    /// when the text is the same unit for unit up to the quote: a key is remembered only when it stands in the text
    /// without escapes, so equal text is an equal name. (In Chrome 148 an escaped name can be read as another one.)
    fn key<const FAST: bool>(&mut self, or: &str) -> Result<Key, Halt> {
        self.space()?;
        if !self.eat(b'"') {
            return Err(self.fault(or));
        }
        let expected = if FAST { self.last.and_then(|i| self.seen.get(self.seen[i].then)) } else { None };
        let known = expected.and_then(|seen| {
            let end = self.at + seen.text.len();
            let same = self.text.get(self.at..end) == Some(&self.text[seen.text.clone()]) && is(self.text.get(end).copied(), b'"');
            same.then_some((end, seen.key))
        });
        let key = match known {
            Some((end, key)) => {
                self.cx.charge(((end - self.at) / UNITS_PER_CHARGE) as u32)?;
                self.at = end + 1;
                self.last = self.last.map(|i| self.seen[i].then);
                key
            }
            None => {
                let place = self.string::<FAST>()?;
                let units = place.clone().map_or(&self.decoded[..], |place| &self.text[place]);
                let key = Key::of_units(units, |u| self.cx.store().intern(u)).map_err(|_| Halt::Unsupported("out of memory"))?;
                if let Some(place) = place {
                    self.remember(key, place);
                }
                key
            }
        };
        self.space()?;
        if !self.eat(b':') {
            return Err(self.fault(fault::COLON));
        }
        Ok(key)
    }

    fn remember(&mut self, key: Key, text: Range<usize>) {
        let found = self.seen.iter().position(|seen| seen.key == key);
        if found.is_none() && self.seen.len() == REMEMBERED {
            self.last = None;
            return;
        }
        let at = found.unwrap_or(self.seen.len());
        if found.is_none() {
            self.seen.push(Seen { text, key, then: usize::MAX });
        }
        if let Some(last) = self.last {
            self.seen[last].then = at;
        }
        self.last = Some(at);
    }
}

/// The value `text` writes. `FAST` is how it is always read; without it nothing is taken for known, each string goes
/// through the decoder, each number through the language's own conversion, and each property is made as an assignment
/// makes one. The answer is the same: nobody else has the objects yet, so nothing can refuse a property or see it come.
///
/// With a `log`, where each value stands in the text is kept there for the reviver.
fn read<'s, const FAST: bool, S: Store>(cx: &'s Scope<'_, S>, text: &[u16], mut log: Option<&mut Log<'_>>) -> Out<'s> {
    // The container under way, the last value finished, and the containers round the one under way.
    let (current, value, open) = (register(cx)?, register(cx)?, cx.array()?);
    // The key in each open container of what is being read, and whether the container is an array.
    let mut levels: Vec<(Key, bool)> = Vec::new();
    let mut r = Reader::new(cx, text);
    'value: loop {
        cx.charge(1)?;
        r.space()?;
        let start = r.at;
        let each = cx.child();
        let made = match r.start() {
            b'"' => {
                r.at += 1;
                match r.string::<FAST>()? {
                    Some(place) => each.string_units(&text[place])?,
                    None => each.string_units(&r.decoded)?,
                }
            }
            b'-' | b'0'..=b'9' => each.number(r.number::<FAST>()?),
            b't' => {
                r.word("true")?;
                each.boolean(true)
            }
            b'f' => {
                r.word("false")?;
                each.boolean(false)
            }
            b'n' => {
                r.word("null")?;
                each.null()
            }
            c @ (b'[' | b'{') => {
                r.at += 1;
                let array = c == b'[';
                let made = if array { each.array()? } else { each.object()? };
                r.space()?;
                if !r.eat(if array { b']' } else { b'}' }) {
                    if let Some(depth) = levels.len().checked_sub(1) {
                        each.define(open, Key::Index(depth as u32), current, Attrs::DATA)?;
                    }
                    cx.assign(current, made);
                    if let Some(log) = &mut log {
                        log.marks.push(log.waiting.len());
                    }
                    let key = if array { Key::Index(0) } else { r.key::<FAST>(fault::NAME)? };
                    levels.push((key, array));
                    continue 'value;
                }
                if let Some(log) = &mut log {
                    log.marks.push(log.waiting.len());
                }
                made
            }
            _ => return Err(r.unexpected()),
        };
        cx.assign(value, made);
        // An empty container was opened in the log and is closed there at once.
        let mut container = each.is_object(value);
        drop(each);
        loop {
            let each = cx.child();
            if let Some(log) = &mut log {
                let key = levels.last().map_or(names::EMPTY, |(key, _)| *key);
                log.finished(&each, key, value, if container { None } else { Some(start..r.at) })?;
            }
            let Some((key, array)) = levels.last_mut() else {
                r.space()?;
                return if r.at == text.len() { Ok(value) } else { Err(r.fault(fault::REST)) };
            };
            if FAST {
                each.define(current, *key, value, Attrs::DATA)?;
            } else {
                each.create(current, *key, value)?;
            }
            r.space()?;
            if r.eat(b',') {
                *key = match *key {
                    Key::Index(i) if *array => next_index(i)?,
                    _ => r.key::<FAST>(fault::QUOTED_NAME)?,
                };
                continue 'value;
            }
            if !r.eat(if *array { b']' } else { b'}' }) {
                return Err(r.fault(if *array { fault::COMMA_OR_BRACKET } else { fault::COMMA_OR_BRACE }));
            }
            // It is finished, and the next value of what holds it.
            cx.assign(value, current);
            container = true;
            levels.pop();
            if let Some(depth) = levels.len().checked_sub(1) {
                cx.assign(current, each.get(open, Key::Index(depth as u32))?);
            }
        }
    }
}

/// The index after `i`, up to the last an array can have.
fn next_index(i: u32) -> Result<Key, Halt> {
    let next = i.checked_add(1).filter(|i| *i != u32::MAX);
    next.map(Key::Index).ok_or(Halt::Unsupported("an array longer than an array can be"))
}

/// Where the values of a text stand in it, for the reviver.
struct Log<'l> {
    /// The values as they were read, by their numbers in `records`.
    originals: Local<'l>,
    /// Every value after what it holds, so the whole text's is the last.
    records: Vec<Record>,
    /// The numbers of what each container holds, by key: its record says which part is its own.
    kids: Vec<(Key, u32)>,
    /// Values whose container is not finished, and where each open container's begin.
    waiting: Vec<(Key, u32)>,
    marks: Vec<usize>,
}

enum Record {
    /// A primitive, and its text.
    Text(Range<usize>),
    /// A container, and its part of `kids`.
    Holds(Range<usize>),
}

impl<'l> Log<'l> {
    fn new(originals: Local<'l>) -> Self {
        Log { originals, records: Vec::new(), kids: Vec::new(), waiting: Vec::new(), marks: Vec::new() }
    }

    fn finished<S: Store>(&mut self, cx: &Scope<'_, S>, key: Key, value: Local, text: Option<Range<usize>>) -> Result<(), Halt> {
        let number = u32::try_from(self.records.len()).ok().filter(|n| *n != u32::MAX).ok_or(Halt::Unsupported("a text with too many values"))?;
        let record = match text {
            Some(text) => Record::Text(text),
            None => {
                let mark = self.marks.pop().unwrap_or(0);
                let mine = &mut self.waiting[mark..];
                // Of two with one key the later counts; the sort keeps their order.
                mine.sort_by_key(|(key, _)| *key);
                let start = self.kids.len();
                for (i, kid) in mine.iter().enumerate() {
                    if mine.get(i + 1).is_none_or(|next| next.0 != kid.0) {
                        self.kids.push(*kid);
                    }
                }
                self.waiting.truncate(mark);
                Record::Holds(start..self.kids.len())
            }
        };
        self.records.push(record);
        self.waiting.push((key, number));
        cx.define(self.originals, Key::Index(number), value, Attrs::DATA)
    }

    /// The number of what `container` held at `key` when it was read.
    fn kid(&self, container: Option<u32>, key: Key) -> Option<u32> {
        match self.records.get(container? as usize)? {
            Record::Holds(part) => {
                let kids = &self.kids[part.clone()];
                kids.binary_search_by_key(&key, |(key, _)| *key).ok().map(|i| kids[i].1)
            }
            Record::Text(_) => None,
        }
    }
}

/// `InternalizeJSONProperty` from the top: the reviver is called for every property, those of a container before the
/// container itself. Its third argument has the text of a primitive that still is the value that was read.
fn revive<'s, S: Store>(cx: &'s Scope<'_, S>, reviver: Local, text: &[u16], log: &Log<'_>, whole: Local) -> Out<'s> {
    // What has the property at hand, its value, and the holders of the containers under way.
    let (holder, value, open) = (cx.object()?, register(cx)?, cx.array()?);
    cx.define(holder, names::EMPTY, whole, Attrs::DATA)?;
    let source = cx.key("source")?;
    let mut levels: Vec<(Level, Option<u32>)> = Vec::new();
    let mut key = names::EMPTY;
    let mut record = log.records.len().checked_sub(1).map(|n| n as u32);
    loop {
        cx.charge(1)?;
        let each = cx.child();
        cx.assign(value, each.get(holder, key)?);
        if let Some(number) = record {
            if !each.same_value(value, each.get(log.originals, Key::Index(number))?) {
                record = None;
            }
        }
        let mut finished = !each.is_object(value);
        if !finished {
            if levels.len() == REVIVE_DEPTH {
                return Err(too_deep(cx));
            }
            let keys = if each.is_array(value) { Keys::Below(length_of(&each, value)?) } else { Keys::These(enumerable(&each, value)?) };
            each.define(open, Key::Index(levels.len() as u32), holder, Attrs::DATA)?;
            levels.push((Level { key, keys, at: 0 }, record));
            cx.assign(holder, value);
        }
        drop(each);
        // Until there is a next property to go to.
        loop {
            let each = cx.child();
            if finished {
                let context = each.object()?;
                if let Some(Record::Text(place)) = record.and_then(|n| log.records.get(n as usize)) {
                    each.define(context, source, each.string_units(&text[place.clone()])?, Attrs::DATA)?;
                }
                let new = each.call(reviver, holder, &[each.key_value(key)?, value, context])?;
                if levels.is_empty() {
                    cx.assign(value, new);
                    return Ok(value);
                }
                // An object that refuses keeps what it has.
                if each.is_undefined(new) {
                    each.delete(holder, key)?;
                } else {
                    each.create(holder, key, new)?;
                }
            }
            let Some((level, number)) = levels.last_mut() else { return Ok(value) };
            if let Some(next) = level.next(&each)? {
                (key, record) = (next, log.kid(*number, next));
                break;
            }
            // The container itself is next, in what holds it.
            key = level.key;
            record = None;
            finished = true;
            levels.pop();
            cx.assign(value, holder);
            cx.assign(holder, each.get(open, Key::Index(levels.len() as u32))?);
        }
    }
}

// ---- stringify ----

/// `JSON.stringify`. `FAST` is how it is always called; without it the general way is taken at once.
fn write<'s, const FAST: bool, S: Store>(cx: &'s Scope<'_, S>, value: Local, replacer: Local, space: Local) -> Out<'s> {
    let call = cx.is_callable(replacer);
    let list = if !call && cx.is_array(replacer) { Some(property_list(cx, replacer)?) } else { None };
    let gap = gap(cx, space)?;
    let to_json = cx.key("toJSON")?;
    if FAST && !call && list.is_none() && gap.is_none() {
        match plain(&Reading::new(cx), cx.peek(value), to_json) {
            Ok(Some(text)) => return cx.string_units(&text),
            Ok(None) => return Ok(cx.undefined()),
            Err(Left::Halted(halt)) => return Err(halt),
            Err(Left::NotPlain) => {}
        }
    }
    let holder = cx.object()?;
    cx.define(holder, names::EMPTY, value, Attrs::DATA)?;
    let replacer = call.then_some(replacer);
    let (register, open, raw) = (register(cx)?, cx.array()?, cx.key(RAW_JSON)?);
    let writer = Writer { cx, holder, value: register, open, replacer, list, gap, to_json, raw, levels: Vec::new(), out: Vec::new() };
    match writer.write()? {
        Some(text) => cx.string_units(&text),
        None => Ok(cx.undefined()),
    }
}

/// Whether `value` is an object of `class`.
fn is_object_of<S: Store>(cx: &Scope<'_, S>, value: Local, class: Class) -> bool {
    cx.is_object(value) && cx.class(value) == class
}

/// The names a replacer that is a list lets through.
fn property_list<S: Store>(cx: &Scope<'_, S>, list: Local) -> Result<Rc<[Key]>, Halt> {
    let (mut keys, mut have) = (Vec::new(), HashSet::new());
    for i in 0..length_of(cx, list)? {
        cx.charge(1)?;
        let each = cx.child();
        let name = each.get(list, element(&each, i)?)?;
        let counts = match each.kind(name) {
            Kind::String | Kind::Int32 | Kind::Double => true,
            Kind::Object => matches!(each.class(name), Class::Number | Class::String),
            _ => false,
        };
        if counts {
            let key = each.to_key(each.to_string(name)?)?;
            if have.insert(key) {
                keys.push(key);
            }
        }
    }
    Ok(keys.into())
}

/// The indent one level adds, or `None` for a text on one line. In V8 a number between 0 and 1 is an indent of
/// nothing, and the lines break.
fn gap<S: Store>(outer: &Scope<'_, S>, space: Local) -> Result<Option<Vec<u16>>, Halt> {
    let cx = outer.child();
    let number = is_object_of(&cx, space, Class::Number) || matches!(cx.kind(space), Kind::Int32 | Kind::Double);
    if number {
        let n = cx.to_number(space)?;
        return Ok((n > 0.0).then(|| vec![u16::from(b' '); n.min(10.0) as usize]));
    }
    if cx.is_string(space) || is_object_of(&cx, space, Class::String) {
        let mut units = cx.to_units(space)?;
        units.truncate(10);
        return Ok(Some(units).filter(|units| !units.is_empty()));
    }
    Ok(None)
}

/// Writes `units` as a JSON string. A surrogate without its other half is written as an escape. `charge` takes the
/// cost of what was passed over.
fn quote(out: &mut Vec<u16>, units: &[u16], charge: impl Fn(u32) -> Result<(), Halt>) -> Result<(), Halt> {
    out.push(u16::from(b'"'));
    let mut at = 0;
    while at < units.len() {
        let part = &units[at..units.len().min(at + CHUNK)];
        let run = part.iter().position(|u| *u < 32 || *u == 34 || *u == 92 || (0xD800..0xE000).contains(u)).unwrap_or(part.len());
        out.extend_from_slice(&part[..run]);
        at += run;
        charge((run / UNITS_PER_CHARGE) as u32 + 1)?;
        if run == part.len() {
            continue;
        }
        let unit = units[at];
        at += 1;
        let short = match unit {
            8 => b'b',
            9 => b't',
            10 => b'n',
            12 => b'f',
            13 => b'r',
            34 => b'"',
            92 => b'\\',
            0xD800..=0xDBFF if units.get(at).is_some_and(|low| (0xDC00..0xE000).contains(low)) => {
                out.extend([unit, units[at]]);
                at += 1;
                continue;
            }
            _ => {
                push(out, &format!("\\u{unit:04x}"));
                continue;
            }
        };
        out.extend([92, u16::from(short)]);
    }
    out.push(u16::from(b'"'));
    Ok(())
}

/// Writes a number: what is not finite is `null`.
fn write_number(out: &mut Vec<u16>, d: f64) {
    push(out, &if d.is_finite() { number_to_string(d) } else { "null".to_owned() });
}

/// Writes an integer, which most numbers are.
fn write_int(out: &mut Vec<u16>, i: i32) {
    if i < 0 {
        out.push(u16::from(b'-'));
    }
    let start = out.len();
    let mut n = i.unsigned_abs();
    loop {
        out.push(48 + (n % 10) as u16);
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out[start..].reverse();
}

/// Writes a property's name.
fn write_key<S: Store>(out: &mut Vec<u16>, store: &S, key: Key, charge: impl Fn(u32) -> Result<(), Halt>) -> Result<(), Halt> {
    match key {
        Key::Index(i) => {
            push(out, &format!("\"{i}\""));
            Ok(())
        }
        Key::Name(atom) => store.with_string(store.atom(atom), |units| quote(out, units, charge)),
        Key::Symbol(_) | Key::Private(_) => Err(Halt::Unsupported("a key that is not a string")),
    }
}

/// `SerializeJSONProperty` and what it calls, for any value: every getter, `toJSON` and replacer runs where the
/// language says.
struct Writer<'a, 'v, S: Store> {
    cx: &'a Scope<'v, S>,
    /// What has the property at hand, and the property's value.
    holder: Local<'a>,
    value: Local<'a>,
    /// The holders of the containers under way: the first is the object round the whole value.
    open: Local<'a>,
    replacer: Option<Local<'a>>,
    list: Option<Rc<[Key]>>,
    gap: Option<Vec<u16>>,
    to_json: Key,
    raw: Key,
    /// The containers under way, and whether anything was written into each.
    levels: Vec<(Level, bool)>,
    out: Vec<u16>,
}

impl<S: Store> Writer<'_, '_, S> {
    fn write(mut self) -> Result<Option<Vec<u16>>, Halt> {
        if !self.property(names::EMPTY)? {
            return Ok(None);
        }
        while let Some((level, wrote)) = self.levels.last_mut() {
            if self.out.len() > MAX_LENGTH {
                return Err(self.cx.range_error("Invalid string length"));
            }
            if let Some(key) = level.next(self.cx)? {
                let array = matches!(level.keys, Keys::Below(_));
                if !self.property(key)? && array {
                    self.begin(key)?;
                    push(&mut self.out, "null");
                }
                continue;
            }
            let (wrote, array) = (*wrote, matches!(level.keys, Keys::Below(_)));
            self.levels.pop();
            if wrote {
                self.line();
            }
            self.out.push(u16::from(if array { b']' } else { b'}' }));
            let each = self.cx.child();
            self.cx.assign(self.holder, each.get(self.open, Key::Index(self.levels.len() as u32))?);
        }
        if self.out.len() > MAX_LENGTH {
            return Err(self.cx.range_error("Invalid string length"));
        }
        Ok(Some(self.out))
    }

    /// A new line at the depth of what is open, when there is an indent.
    fn line(&mut self) {
        if let Some(gap) = &self.gap {
            self.out.push(10);
            for _ in 0..self.levels.len() {
                self.out.extend_from_slice(gap);
            }
        }
    }

    /// What comes before the value of `key`: the comma, the line and an object's name.
    fn begin(&mut self, key: Key) -> Result<(), Halt> {
        let Some((level, wrote)) = self.levels.last_mut() else { return Ok(()) };
        let array = matches!(level.keys, Keys::Below(_));
        if std::mem::replace(wrote, true) {
            self.out.push(u16::from(b','));
        }
        self.line();
        if !array {
            write_key(&mut self.out, self.cx.store(), key, |n| self.cx.charge(n))?;
            push(&mut self.out, if self.gap.is_none() { ":" } else { ": " });
        }
        // An indent is written again on every line.
        self.cx.charge((self.levels.len() * self.gap.as_ref().map_or(0, Vec::len) / UNITS_PER_CHARGE) as u32)
    }

    /// Writes the property `key` of the holder, or opens it when it is a container. `false` when its value has no
    /// text, and nothing was written.
    fn property(&mut self, key: Key) -> Result<bool, Halt> {
        self.cx.charge(1)?;
        let each = self.cx.child();
        let value = self.value;
        self.cx.assign(value, each.get(self.holder, key)?);
        if matches!(each.kind(value), Kind::Object | Kind::BigInt) {
            let to_json = each.get(value, self.to_json)?;
            if each.is_callable(to_json) {
                self.cx.assign(value, each.call(to_json, value, &[each.key_value(key)?])?);
            }
        }
        if let Some(replacer) = self.replacer {
            self.cx.assign(value, each.call(replacer, self.holder, &[each.key_value(key)?, value])?);
        }
        if each.is_object(value) {
            match each.class(value) {
                Class::Number => self.cx.assign(value, each.number(each.to_number(value)?)),
                Class::String => self.cx.assign(value, each.to_string(value)?),
                Class::Boolean | Class::BigInt => self.cx.assign(value, each.slot(value, 0)?),
                _ => {}
            }
        }
        let kind = each.kind(value);
        if matches!(kind, Kind::Undefined | Kind::Hole | Kind::Symbol) || each.is_callable(value) {
            return Ok(false);
        }
        if kind == Kind::BigInt {
            return Err(each.type_error("Do not know how to serialize a BigInt"));
        }
        self.begin(key)?;
        match kind {
            // Its text, as it is. The property is frozen, so it is still the one it was made with.
            Kind::Object if each.class(value) == Class::RawJson => {
                let store = self.cx.store();
                let text = store.own(each.peek(value), self.raw).ok_or(Halt::Unsupported("raw JSON without a text"))?;
                store.with_string(text.value, |units| {
                    self.out.extend_from_slice(units);
                    self.cx.charge((units.len() / UNITS_PER_CHARGE) as u32)
                })?;
            }
            Kind::Object => {
                drop(each);
                self.enter(key)?;
            }
            Kind::String => {
                let store = self.cx.store();
                store.with_string(each.peek(value), |units| quote(&mut self.out, units, |n| self.cx.charge(n)))?;
            }
            Kind::Bool => push(&mut self.out, if each.to_boolean(value) { "true" } else { "false" }),
            Kind::Null => push(&mut self.out, "null"),
            _ => write_number(&mut self.out, each.to_number(value)?),
        }
        Ok(true)
    }

    /// Opens the container that is the value of `key`.
    fn enter(&mut self, key: Key) -> Result<(), Halt> {
        let cx = self.cx;
        if self.levels.len() == STRINGIFY_DEPTH {
            return Err(too_deep(cx));
        }
        cx.charge((self.levels.len() / UNITS_PER_CHARGE) as u32)?;
        if let Some(first) = (1..=self.levels.len()).find(|i| self.container(*i).bits() == cx.peek(self.value).bits()) {
            return Err(self.circle(first, key)?);
        }
        let each = cx.child();
        let array = each.is_array(self.value);
        let keys = if array {
            Keys::Below(length_of(&each, self.value)?)
        } else {
            Keys::These(match &self.list {
                Some(list) => list.clone(),
                None => enumerable(&each, self.value)?,
            })
        };
        each.define(self.open, Key::Index(self.levels.len() as u32), self.holder, Attrs::DATA)?;
        cx.assign(self.holder, self.value);
        self.levels.push((Level { key, keys, at: 0 }, false));
        self.out.push(u16::from(if array { b'[' } else { b'{' }));
        Ok(())
    }

    /// Container `i` of those under way, the outermost being 1: the holders after the first, and the holder now.
    fn container(&self, i: usize) -> S::V {
        if i == self.levels.len() {
            return self.cx.peek(self.holder);
        }
        self.cx.store().own(self.cx.peek(self.open), Key::Index(i as u32)).map_or(S::V::undefined(), |own| own.value)
    }

    /// The error for a value that is container `first` again, as the property `key` of the innermost: the way round,
    /// drawn with the names of the constructors. Where one of the names is not known, reading the message stops.
    #[cold]
    fn circle(&self, first: usize, key: Key) -> Result<Halt, Halt> {
        let cx = self.cx;
        let last = self.levels.len();
        let mut out = Vec::new();
        push(&mut out, "Converting circular structure to JSON\n    --> starting at object with constructor ");
        let mut known = self.constructor(&mut out, first)?;
        // The two after the first and the last one, with the rest left out.
        for i in first + 1..=last {
            if last - first > 3 && (first + 3..last).contains(&i) {
                if i == first + 3 {
                    push(&mut out, "\n    |     ...");
                }
                continue;
            }
            push(&mut out, "\n    |     ");
            self.step(&mut out, i - 1, self.levels[i - 1].0.key)?;
            push(&mut out, " -> object with constructor ");
            known &= self.constructor(&mut out, i)?;
        }
        push(&mut out, "\n    --- ");
        self.step(&mut out, last, key)?;
        push(&mut out, " closes the circle");
        Ok(throw(cx, ErrorKind::Type, known.then_some(&out)))
    }

    /// Writes how `key` is come to from container `from`.
    fn step(&self, out: &mut Vec<u16>, from: usize, key: Key) -> Result<(), Halt> {
        if matches!(self.levels[from - 1].0.keys, Keys::Below(_)) {
            push(out, "index ");
        } else if key == names::EMPTY {
            push(out, "<anonymous>");
            return Ok(());
        } else {
            push(out, "property '");
        }
        let each = self.cx.child();
        out.extend(each.units(each.key_value(key)?));
        if !matches!(self.levels[from - 1].0.keys, Keys::Below(_)) {
            push(out, "'");
        }
        Ok(())
    }

    /// Writes the name of the constructor of container `i`. `false` when it is not known: an object does not keep
    /// yet what made it. For an array and for `arguments` it is certain as long as nothing on the way to the built-in
    /// prototype says otherwise and the built-in constructor has the name it was made with.
    fn constructor(&self, out: &mut Vec<u16>, i: usize) -> Result<bool, Halt> {
        let cx = self.cx.child();
        let store = cx.store();
        let object = self.container(i);
        let (proto, function, called, name) = match store.class(object) {
            Class::Array => (intrinsic::ARRAY_PROTO, kept::ARRAY, "Array", "'Array'"),
            Class::Arguments => (intrinsic::OBJECT_PROTO, kept::OBJECT, "Object", "'Arguments'"),
            _ => return Ok(false),
        };
        push(out, name);
        let (proto, function) = (cx.peek(cx.at(proto)), cx.peek(cx.at(function)));
        let is_own = |of: S::V, key: Key, right: &dyn Fn(S::V) -> bool| store.own(of, key).is_some_and(|own| !own.attrs.accessor() && right(own.value));
        let lacks = |of: S::V, key: Key| store.own(of, key).is_none();
        let over = store.proto(object);
        let usual = over.kind() == Kind::Null
            || over.bits() == proto.bits() && lacks(proto, Key::TO_STRING_TAG) && is_own(proto, names::CONSTRUCTOR, &|v| v.bits() == function.bits());
        let same_name = |v: S::V| v.kind() == Kind::String && store.with_string(v, |units| called.encode_utf16().eq(units.iter().copied()));
        Ok(usual && lacks(object, Key::TO_STRING_TAG) && lacks(object, names::CONSTRUCTOR) && is_own(function, names::NAME, &same_name))
    }
}

// ---- the pass over plain data ----

/// What that pass may do: read, and be stopped. Its values are not rooted, so nothing here may allocate in the heap;
/// the pass has no other way to it.
mod reading {
    use super::{quote, write_key};
    use sg_vm::{Class, Halt, Key, Own, Scope, Store};

    pub struct Reading<'a, 'v, S: Store> {
        cx: &'a Scope<'v, S>,
    }

    impl<'a, 'v, S: Store> Reading<'a, 'v, S> {
        pub fn new(cx: &'a Scope<'v, S>) -> Self {
            Reading { cx }
        }

        pub fn charge(&self, units: u32) -> Result<(), Halt> {
            self.cx.charge(units)
        }

        pub fn intrinsic(&self, at: usize) -> S::V {
            self.cx.peek(self.cx.at(at))
        }

        pub fn class(&self, object: S::V) -> Class {
            self.cx.store().class(object)
        }

        pub fn callable(&self, object: S::V) -> bool {
            self.cx.store().callable(object).is_some()
        }

        pub fn proto(&self, object: S::V) -> S::V {
            self.cx.store().proto(object)
        }

        pub fn own(&self, object: S::V, key: Key) -> Option<Own<S::V>> {
            self.cx.store().own(object, key)
        }

        pub fn own_keys(&self, object: S::V, out: &mut Vec<Key>) {
            self.cx.store().own_keys(object, out);
        }

        pub fn length(&self, array: S::V) -> u32 {
            self.cx.store().length(array)
        }

        /// What a wrapper wraps.
        pub fn wrapped(&self, object: S::V) -> S::V {
            self.cx.store().slot(object, 0)
        }

        pub fn write_string(&self, out: &mut Vec<u16>, string: S::V) -> Result<(), Halt> {
            self.cx.store().with_string(string, |units| quote(out, units, |n| self.charge(n)))
        }

        pub fn write_key(&self, out: &mut Vec<u16>, key: Key) -> Result<(), Halt> {
            write_key(out, self.cx.store(), key, |n| self.charge(n))
        }
    }
}

/// Why the pass ended without a text.
#[derive(Debug, PartialEq)]
enum Left {
    Halted(Halt),
    NotPlain,
}

impl From<Halt> for Left {
    fn from(halt: Halt) -> Self {
        Left::Halted(halt)
    }
}

/// A container the pass is in.
struct Under<V> {
    object: V,
    array: bool,
    /// An array's elements, or the part of `Pass::keys` that is an object's, from the next one on.
    left: Range<usize>,
    /// Where its keys begin.
    keys: usize,
    wrote: bool,
}

struct Pass<'r, 'a, 'v, S: Store> {
    read: &'r Reading<'a, 'v, S>,
    to_json: Key,
    under: Vec<Under<S::V>>,
    keys: Vec<Key>,
    out: Vec<u16>,
    /// The last prototype found to have no `toJSON`, itself or above it. Nothing changes while the pass runs.
    clean: Option<S::V>,
    /// The depth at which to look for a circle next.
    look: usize,
    deepest: usize,
    /// Whether there was a value of a kind that Chrome does not take past its depth limit.
    limited: bool,
}

/// `JSON.stringify(root)` when all of it is plain data: no getter, no `toJSON`, no wrapper that converts, no element
/// from a prototype. `None` is `undefined`. The text is the one [`Writer`] gives, since on such data that runs no code
/// of the program's and so reads the same properties in the same order. At anything else this answers `NotPlain`
/// and whoever called starts again from the beginning: nothing was done that a program could notice.
///
/// Its values are held without roots, so nothing in it may allocate in the heap. [`Reading`] is all it is given.
fn plain<S: Store>(read: &Reading<'_, '_, S>, root: S::V, to_json: Key) -> Result<Option<Vec<u16>>, Left> {
    let mut pass = Pass { read, to_json, under: Vec::new(), keys: Vec::new(), out: Vec::new(), clean: None, look: 64, deepest: 0, limited: false };
    if !pass.property(None, root)? {
        return Ok(None);
    }
    while let Some(under) = pass.under.last_mut() {
        let Some(at) = under.left.next() else {
            pass.out.push(u16::from(if under.array { b']' } else { b'}' }));
            pass.keys.truncate(under.keys);
            pass.under.pop();
            continue;
        };
        read.charge(1)?;
        let object = under.object;
        if under.array {
            let key = Key::Index(at as u32);
            let there = match read.own(object, key) {
                Some(own) if own.attrs.accessor() => return Err(Left::NotPlain),
                Some(own) => pass.property(None, own.value)?,
                None => {
                    pass.nothing_above(object, key)?;
                    false
                }
            };
            if !there {
                pass.begin(None)?;
                push(&mut pass.out, "null");
            }
        } else {
            let key = pass.keys[at];
            if matches!(key, Key::Symbol(_)) {
                continue;
            }
            let own = read.own(object, key).ok_or(Left::NotPlain)?;
            if !own.attrs.enumerable() {
                continue;
            }
            if own.attrs.accessor() {
                return Err(Left::NotPlain);
            }
            pass.limited |= matches!(key, Key::Index(_));
            pass.property(Some(key), own.value)?;
        }
        // Past the limit the general way gives the error, or whatever comes before it. Past the longest string too.
        if pass.limited && pass.deepest > STRINGIFY_DEPTH || pass.out.len() > MAX_LENGTH {
            return Err(Left::NotPlain);
        }
    }
    Ok(Some(pass.out))
}

impl<S: Store> Pass<'_, '_, '_, S> {
    /// Leaves unless nothing above `object` has `key`.
    fn nothing_above(&self, object: S::V, key: Key) -> Result<(), Left> {
        let mut proto = self.read.proto(object);
        while proto.is_object() {
            self.read.charge(1)?;
            if self.read.own(proto, key).is_some() {
                return Err(Left::NotPlain);
            }
            proto = self.read.proto(proto);
        }
        Ok(())
    }

    /// Leaves unless `object` has no `toJSON` anywhere.
    fn no_to_json(&mut self, object: S::V) -> Result<(), Left> {
        if self.read.own(object, self.to_json).is_some() {
            return Err(Left::NotPlain);
        }
        let proto = self.read.proto(object);
        if self.clean.is_none_or(|clean| clean.bits() != proto.bits()) {
            self.nothing_above(object, self.to_json)?;
            self.clean = Some(proto);
        }
        Ok(())
    }

    /// The comma and an object's name, before a value.
    fn begin(&mut self, key: Option<Key>) -> Result<(), Halt> {
        if let Some(under) = self.under.last_mut() {
            if std::mem::replace(&mut under.wrote, true) {
                self.out.push(u16::from(b','));
            }
        }
        if let Some(key) = key {
            self.read.write_key(&mut self.out, key)?;
            self.out.push(u16::from(b':'));
        }
        Ok(())
    }

    /// As [`Writer::property`].
    fn property(&mut self, key: Option<Key>, value: S::V) -> Result<bool, Left> {
        match value.kind() {
            Kind::Undefined | Kind::Symbol => return Ok(false),
            Kind::Hole | Kind::BigInt => return Err(Left::NotPlain),
            Kind::Object => return self.object(key, value),
            _ => self.begin(key)?,
        }
        self.primitive(value)?;
        Ok(true)
    }

    fn primitive(&mut self, value: S::V) -> Result<(), Halt> {
        if value.kind() == Kind::String {
            return self.read.write_string(&mut self.out, value);
        }
        if let Some(i) = value.as_int32() {
            write_int(&mut self.out, i);
        } else if let Some(d) = value.as_f64() {
            write_number(&mut self.out, d);
        } else {
            push(&mut self.out, value.as_bool().map_or("null", |b| if b { "true" } else { "false" }));
        }
        Ok(())
    }

    fn object(&mut self, key: Option<Key>, object: S::V) -> Result<bool, Left> {
        self.no_to_json(object)?;
        if self.read.callable(object) {
            self.limited = true;
            return Ok(false);
        }
        let class = self.read.class(object);
        let usual = match class {
            Class::Boolean => {
                self.begin(key)?;
                self.primitive(self.read.wrapped(object))?;
                return Ok(true);
            }
            Class::Array => intrinsic::ARRAY_PROTO,
            Class::Ordinary | Class::Error => intrinsic::OBJECT_PROTO,
            _ => return Err(Left::NotPlain),
        };
        self.limited |= class == Class::Error || self.read.proto(object).bits() != self.read.intrinsic(usual).bits();
        self.begin(key)?;
        let array = class == Class::Array;
        let keys = self.keys.len();
        let left = if array {
            0..self.read.length(object) as usize
        } else {
            self.read.own_keys(object, &mut self.keys);
            keys..self.keys.len()
        };
        self.under.push(Under { object, array, left, keys, wrote: false });
        self.out.push(u16::from(if array { b'[' } else { b'{' }));
        self.deepest = self.deepest.max(self.under.len());
        if self.under.len() == self.look {
            self.look *= 2;
            self.no_circle()?;
        }
        Ok(true)
    }

    /// Leaves when a container is inside itself. A circle never ends, so the depth comes to the next look at it;
    /// looking only when the depth has doubled keeps the cost of a deep value in proportion to it.
    fn no_circle(&self) -> Result<(), Left> {
        self.read.charge(self.under.len() as u32)?;
        let mut have = HashSet::with_capacity(self.under.len());
        if self.under.iter().all(|under| have.insert(under.object.bits())) {
            Ok(())
        } else {
            Err(Left::NotPlain)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sg_vm::model::Model;
    use sg_vm::Vm;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    const TURN: u64 = 7;

    /// A realm, and the word that stops it.
    fn realm(stress: u32) -> (Vm<Model>, Arc<AtomicU64>) {
        let mut vm = Vm::new(Model::new(1 << 17, stress)).unwrap();
        // The budget for the stack is counted from where a program starts, and none does here.
        vm.set_native_stack(usize::MAX);
        let word = Arc::new(AtomicU64::new(0));
        vm.set_interrupt(word.clone(), TURN);
        crate::install(&vm).unwrap();
        (vm, word)
    }

    const PIECES: &[&str] =
        &["a", "b", "key", "é", "\u{4e2d}", "\u{1f600}", "\\n", "\\\"", "\\\\", "\\/", "\\u0041", "\\ud83d", "\\uDE00", "\\u001f", "0", "7"];
    const NUMBERS: &[&str] = &[
        "-0", "0", "-1", "1.5", "1e21", "1E-7", "-12.25e+2", "999999999", "1000000000", "2147483648", "0.1", "1e400", "5e-324",
        "123456789012345678901234567890",
    ];

    struct Random(u64);

    impl Random {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self.0 * 16807 % 2_147_483_647;
            self.0 % n
        }

        fn pick<'t>(&mut self, of: &[&'t str]) -> &'t str {
            of[self.below(of.len() as u64) as usize]
        }

        fn space(&mut self, out: &mut String) {
            let space = self.pick(&["", "", "", "", " ", "\n", "\r\n", "\t "]);
            out.push_str(space);
        }

        fn string(&mut self, out: &mut String) {
            out.push('"');
            for _ in 0..self.below(4) {
                let piece = self.pick(PIECES);
                out.push_str(piece);
            }
            out.push('"');
        }

        fn value(&mut self, out: &mut String, depth: u64) {
            self.space(out);
            match self.below(if depth == 0 { 6 } else { 10 }) {
                0 => out.push_str(self.pick(&["true", "false", "null"])),
                1 | 2 => self.string(out),
                3 => out.push_str(&self.below(100_000).to_string()),
                4 | 5 => {
                    let number = self.pick(NUMBERS);
                    out.push_str(number);
                }
                6 | 7 => {
                    out.push('[');
                    for i in 0..self.below(5) {
                        if i > 0 {
                            out.push(',');
                        }
                        self.value(out, depth - 1);
                    }
                    self.space(out);
                    out.push(']');
                }
                _ => {
                    out.push('{');
                    for i in 0..self.below(5) {
                        if i > 0 {
                            out.push(',');
                        }
                        self.space(out);
                        let name = self.pick(&["\"a\"", "\"b\"", "\"name\"", "\"__proto__\"", "\"0\"", "\"10\"", "\"\"", ""]);
                        if name.is_empty() {
                            self.string(out);
                        } else {
                            out.push_str(name);
                        }
                        self.space(out);
                        out.push(':');
                        self.value(out, depth - 1);
                    }
                    self.space(out);
                    out.push('}');
                }
            }
            self.space(out);
        }
    }

    /// Everything a program could tell about a value made by `parse`.
    fn describe<S: Store>(cx: &Scope<'_, S>, value: Local, out: &mut String) {
        let each = cx.child();
        match each.kind(value) {
            Kind::String => out.push_str(&format!("{:?}", each.units(value))),
            Kind::Int32 | Kind::Double => out.push_str(&format!("{:x}", each.to_number(value).unwrap().to_bits())),
            Kind::Object => {
                out.push_str(&format!("{:?}(", each.class(value)));
                for key in each.own_keys(value).unwrap() {
                    let one = each.child();
                    let (attrs, held, _) = one.own(value, key).unwrap().unwrap();
                    out.push_str(&format!("{key:?} {attrs:?} "));
                    describe(&one, held, out);
                }
                out.push(')');
            }
            kind => out.push_str(&format!("{kind:?}{} ", each.to_boolean(value))),
        }
    }

    /// The value described, or the error's class and message.
    fn outcome<S: Store>(cx: &Scope<'_, S>, done: Out<'_>) -> String {
        let mut out = String::new();
        match done {
            Ok(value) => describe(cx, value, &mut out),
            Err(Halt::Throw) => {
                let each = cx.child();
                let error = each.caught().unwrap();
                let message = each.get(error, names::MESSAGE).unwrap();
                out.push_str("throws ");
                describe(&each, message, &mut out);
            }
            Err(halt) => out = format!("{halt:?}"),
        }
        out
    }

    fn parsed<const FAST: bool, S: Store>(cx: &Scope<'_, S>, text: &[u16]) -> String {
        let each = cx.child();
        outcome(&each, read::<FAST, S>(&each, text, None))
    }

    fn written<const FAST: bool, S: Store>(cx: &Scope<'_, S>, value: Local) -> String {
        let each = cx.child();
        outcome(&each, write::<FAST, S>(&each, value, each.undefined(), each.undefined()))
    }

    /// Whether the pass over plain data goes through to the end.
    fn is_plain<S: Store>(cx: &Scope<'_, S>, value: Local) -> bool {
        let to_json = cx.key("toJSON").unwrap();
        match plain(&Reading::new(cx), cx.peek(value), to_json) {
            Ok(_) => true,
            Err(left) => {
                assert_eq!(left, Left::NotPlain);
                false
            }
        }
    }

    #[test]
    fn both_ways_read_and_write_the_same() {
        for (stress, texts) in [(0, 3000), (1, 150)] {
            let (vm, _word) = realm(stress);
            let cx = vm.scope();
            let mut random = Random(1 + u64::from(stress));
            let (mut good, mut bad) = (0, 0);
            for _ in 0..texts {
                let mut text = String::new();
                random.value(&mut text, 5);
                let mut text: Vec<u16> = text.encode_utf16().collect();
                let whole = parsed::<true, _>(&cx, &text);
                assert_eq!(whole, parsed::<false, _>(&cx, &text), "{}", String::from_utf16_lossy(&text));
                let each = cx.child();
                if let Ok(value) = read::<true, _>(&each, &text, None) {
                    good += 1;
                    assert!(is_plain(&each, value));
                    assert_eq!(written::<true, _>(&each, value), written::<false, _>(&each, value), "{}", String::from_utf16_lossy(&text));
                } else {
                    each.caught().unwrap();
                }
                drop(each);
                // The same text with one thing wrong with it, mostly.
                let at = random.below(text.len() as u64) as usize;
                match random.below(3) {
                    0 => text.truncate(at),
                    1 => drop(text.remove(at)),
                    _ => text[at] = u16::from(random.pick(&["\"", "\\", "{", "}", "[", ",", ":", "1", "e", "-", "\n", "\u{1}"]).as_bytes()[0]),
                }
                let broken = parsed::<true, _>(&cx, &text);
                assert_eq!(broken, parsed::<false, _>(&cx, &text), "{}", String::from_utf16_lossy(&text));
                bad += u32::from(broken.starts_with("throws"));
            }
            assert!(good > texts / 2 && bad > texts / 4, "{good} texts were read and {bad} refused");
        }
    }

    fn seven<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
        Ok(cx.int(7))
    }

    /// An object of `class` round `value`.
    fn wrapper<'s, S: Store>(cx: &'s Scope<'_, S>, proto: usize, class: Class, value: Local) -> Local<'s> {
        let object = cx.object_with(cx.at(proto), class, 1).unwrap();
        cx.set_slot(object, 0, value);
        object
    }

    /// Arrays in arrays, `depth` of them, with `leaf` in the innermost.
    fn nested<'s, S: Store>(cx: &'s Scope<'_, S>, depth: usize, leaf: Local) -> Local<'s> {
        let value = register(cx).unwrap();
        cx.assign(value, leaf);
        for _ in 0..depth {
            let each = cx.child();
            let outer = each.array_of(&[value]).unwrap();
            each.assign(value, outer);
        }
        value
    }

    #[test]
    fn both_ways_write_values_no_text_makes() {
        for stress in [0, 1] {
            let (vm, _word) = realm(stress);
            let cx = vm.scope();
            let one = cx.int(1);
            let own = |object: Local, name: &str, value: Local, attrs: Attrs| cx.define(object, cx.key(name).unwrap(), value, attrs).unwrap();
            let with = |name: &str, value: Local, attrs: Attrs| {
                let object = cx.object().unwrap();
                own(object, "first", one, Attrs::DATA);
                own(object, name, value, attrs);
                own(object, "last", one, Attrs::DATA);
                object
            };
            let function = cx.function("seven", 0, seven).unwrap();
            let symbol = cx.symbol(cx.undefined()).unwrap();
            let text = cx.string("a\u{1f600}\u{1}").unwrap();

            let holes = cx.array().unwrap();
            cx.define(holes, Key::Index(3), one, Attrs::DATA).unwrap();
            let numbers = [cx.number(-0.0), cx.number(f64::NAN), cx.number(0.1), cx.int(i32::MIN)];
            let others = [function, symbol, cx.undefined(), cx.null(), text];
            let list = cx.array_of(&[numbers.as_slice(), others.as_slice()].concat()).unwrap();
            let named = cx.array_of(&[one]).unwrap();
            own(named, "name", one, Attrs::DATA);
            let by_symbol = with("x", one, Attrs::DATA);
            cx.define(by_symbol, cx.to_key(symbol).unwrap(), one, Attrs::DATA).unwrap();
            let frozen = with("x", one, Attrs::ENUMERABLE);
            cx.prevent_extensions(frozen);
            let bare = cx.object_with(cx.null(), Class::Ordinary, 0).unwrap();
            own(bare, "x", one, Attrs::DATA);
            let below = cx.object_with(bare, Class::Ordinary, 0).unwrap();
            own(below, "y", one, Attrs::DATA);
            let error = cx.error_object(cx.at(intrinsic::ERROR_PROTO)).unwrap();
            own(error, "x", one, Attrs::DATA);
            let getter = cx.object().unwrap();
            cx.define_accessor(getter, cx.key("x").unwrap(), function, cx.undefined(), Attrs::ENUMERABLE).unwrap();
            let hidden_getter = cx.object().unwrap();
            cx.define_accessor(hidden_getter, cx.key("x").unwrap(), function, cx.undefined(), Attrs::NONE).unwrap();
            let getter_in_array = cx.array().unwrap();
            cx.define_accessor(getter_in_array, Key::Index(1), function, cx.undefined(), Attrs::ENUMERABLE).unwrap();
            let above = cx.array().unwrap();
            cx.define(above, Key::Index(0), one, Attrs::DATA).unwrap();
            let from_above = cx.object_with(above, Class::Array, 0).unwrap();
            cx.define(from_above, Key::Index(1), one, Attrs::DATA).unwrap();
            let to_json = with("toJSON", function, Attrs::HIDDEN);
            let below_to_json = cx.object_with(to_json, Class::Ordinary, 0).unwrap();
            let raw = cx.object_with(cx.null(), Class::RawJson, 0).unwrap();
            own(raw, RAW_JSON, text, Attrs::ENUMERABLE);
            let circle = cx.array().unwrap();
            cx.define(circle, Key::Index(0), circle, Attrs::DATA).unwrap();

            let values = [
                ("a string", true, text),
                ("undefined", true, cx.undefined()),
                ("a function", true, function),
                ("a symbol", true, symbol),
                ("holes", true, holes),
                ("a list of primitives", true, list),
                ("an array with a name", true, named),
                ("undefined in an object", true, with("x", cx.undefined(), Attrs::DATA)),
                ("a function in an object", true, with("x", function, Attrs::DATA)),
                ("a hidden property", true, with("x", one, Attrs::HIDDEN)),
                ("a property by a symbol", true, by_symbol),
                ("a frozen object", true, frozen),
                ("an object without a prototype", true, bare),
                ("an object whose prototype has properties", true, below),
                ("an error", true, error),
                ("a getter that is not enumerable", true, hidden_getter),
                ("true in an object", true, wrapper(&cx, intrinsic::BOOLEAN_PROTO, Class::Boolean, cx.boolean(true))),
                ("a getter", false, getter),
                ("a getter in an array", false, getter_in_array),
                ("an element of the prototype's", false, from_above),
                ("toJSON", false, to_json),
                ("toJSON in the prototype", false, below_to_json),
                ("toJSON that is no function", false, with("toJSON", one, Attrs::DATA)),
                ("a number in an object", false, wrapper(&cx, intrinsic::NUMBER_PROTO, Class::Number, one)),
                ("a string in an object", false, wrapper(&cx, intrinsic::STRING_PROTO, Class::String, text)),
                ("a symbol in an object", false, wrapper(&cx, intrinsic::SYMBOL_PROTO, Class::Symbol, symbol)),
                ("raw JSON", false, raw),
                ("a circle", false, circle),
            ];
            for (what, expected, value) in values {
                assert_eq!(is_plain(&cx, value), expected, "{what}");
                assert_eq!(written::<true, _>(&cx, value), written::<false, _>(&cx, value), "{what}");
                let inside = cx.child();
                let list = inside.array_of(&[one, value, one]).unwrap();
                assert_eq!(written::<true, _>(&inside, list), written::<false, _>(&inside, list), "{what}, in an array");
            }
        }
    }

    #[test]
    fn both_ways_end_at_the_same_depth() {
        let (vm, _word) = realm(0);
        let cx = vm.scope();
        let function = cx.function("seven", 0, seven).unwrap();
        for (depth, throws) in [(STRINGIFY_DEPTH - 1, false), (STRINGIFY_DEPTH, false), (STRINGIFY_DEPTH + 1, true)] {
            let value = nested(&cx, depth, function);
            assert_eq!(is_plain(&cx, value), !throws);
            let text = written::<true, _>(&cx, value);
            assert_eq!(text.starts_with("throws"), throws);
            assert_eq!(text, written::<false, _>(&cx, value));
        }
        // Only the pass over plain data goes this deep.
        let deep = nested(&cx, 3 * STRINGIFY_DEPTH, cx.int(1));
        assert!(is_plain(&cx, deep) && written::<false, _>(&cx, deep).starts_with("throws"));
    }

    #[test]
    fn long_work_can_be_stopped() {
        let (vm, word) = realm(0);
        let cx = vm.scope();
        let many = |piece: &str| piece.repeat(200_000);
        let texts = [
            ("one long string", format!("\"{}\"", many("a"))),
            ("escapes", format!("\"{}\"", many("\\n"))),
            ("space", format!("{}1", many(" "))),
            ("digits", many("1")),
            ("elements", format!("[{}1]", many("1,"))),
            ("depth", format!("{}{}", many("["), many("]"))),
            ("one key", format!("{{\"{}\":1}}", many("a"))),
        ];
        let mut sources: Vec<(&str, Vec<u16>)> = texts.iter().map(|(what, text)| (*what, text.encode_utf16().collect())).collect();
        for (what, source) in &sources {
            assert!(read::<true, _>(&cx.child(), source, None).is_ok(), "{what}");
        }
        let long: Vec<Local> = [0, 4, 6].iter().map(|i: &usize| read::<true, _>(&cx, &sources[*i].1, None).unwrap()).collect();
        let sparse = cx.array().unwrap();
        cx.define(sparse, Key::Index(200_000), cx.int(1), Attrs::DATA).unwrap();
        // No text, so only the looking takes time.
        let hidden = cx.object().unwrap();
        for i in 0..20_000 {
            cx.define(hidden, Key::Index(i), cx.int(1), Attrs::HIDDEN).unwrap();
        }
        let deep = nested(&cx, STRINGIFY_DEPTH - 1, cx.int(1));
        // The place of what is wrong is counted from the beginning.
        sources.push(("lines", format!("{}?", many("\n")).encode_utf16().collect()));

        word.store(TURN, Ordering::Relaxed);
        for (what, source) in &sources {
            let each = cx.child();
            assert_eq!(read::<true, _>(&each, source, None).err(), Some(Halt::Interrupted), "{what}");
            assert_eq!(read::<false, _>(&each, source, None).err(), Some(Halt::Interrupted), "{what}");
        }
        for value in long.into_iter().chain([sparse, hidden]) {
            let each = cx.child();
            assert_eq!(write::<true, _>(&each, value, each.undefined(), each.undefined()).err(), Some(Halt::Interrupted));
            assert_eq!(write::<false, _>(&each, value, each.undefined(), each.undefined()).err(), Some(Halt::Interrupted));
        }
        // An indent is most of this text.
        let each = cx.child();
        assert_eq!(write::<true, _>(&each, deep, each.undefined(), each.int(10)).err(), Some(Halt::Interrupted));
    }
}
