//! `JSON.parse` and its reviver, and `JSON.rawJSON`, which reads one primitive.
use super::{enumerable, push, register, too_deep, Keys, Level, Open, CHUNK, NEAR, RAW_JSON, REVIVE_DEPTH, UNITS_PER_CHARGE};
use crate::message::refuse;
use crate::{length_of, Out};
use sg_vm::{names, string_to_number, Args, Attrs, Class, ErrorKind, Halt, Key, Local, Scope, Store};
use std::ops::Range;

pub(super) fn parse<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = cx.to_units(args.get(0))?;
    let reviver = args.get(1);
    if !cx.is_callable(reviver) {
        return read::<true, S>(cx, &text, None);
    }
    let mut log = Log::new(cx.array()?);
    let value = read::<true, S>(cx, &text, Some(&mut log))?;
    revive(cx, reviver, &text, &log, value)
}

/// `JSON.rawJSON`: an object that `stringify` writes as the text it was made from. The text is one primitive, from its
/// first unit to its last.
pub(super) fn raw_json<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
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
    cx.prevent_extensions(raw)?;
    Ok(raw)
}

fn is(unit: Option<u16>, c: u8) -> bool {
    unit == Some(u16::from(c))
}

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
        refuse(self.cx, ErrorKind::Syntax, &message)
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
            return refuse(self.cx, ErrorKind::Syntax, &message);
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
        refuse(self.cx, ErrorKind::Syntax, &message)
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
/// through the decoder, each number through the language's own conversion, no container has a register of its own, and
/// each property is made as an assignment makes one. The answer is the same: nobody else has the objects yet, so nothing can refuse a property or see it come.
///
/// With a `log`, where each value stands in the text is kept there for the reviver.
pub(super) fn read<'s, const FAST: bool, S: Store>(cx: &'s Scope<'_, S>, text: &[u16], mut log: Option<&mut Log<'_>>) -> Out<'s> {
    // The container under way, the last value finished, and the containers round the one under way.
    let (current, value, mut open) = (register(cx)?, register(cx)?, Open::new(if FAST { NEAR } else { 0 }));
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
                    // The last value is in its container already, so its register is free.
                    cx.assign(value, made);
                    drop(each);
                    if let Some(depth) = levels.len().checked_sub(1) {
                        open.put(cx, depth, current)?;
                    }
                    cx.assign(current, value);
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
                open.take(cx, depth, current)?;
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
pub(super) struct Log<'l> {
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
    let (holder, value, mut open) = (cx.object()?, register(cx)?, Open::new(NEAR));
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
            if !each.same_value(value, each.get(log.originals, Key::Index(number))?)? {
                record = None;
            }
        }
        let mut finished = !each.is_object(value);
        if finished {
            drop(each);
        } else {
            if levels.len() == REVIVE_DEPTH {
                return Err(too_deep(cx));
            }
            let keys = if each.is_array(value)? { Keys::Below(length_of(&each, value)?) } else { Keys::These(enumerable(&each, value)?) };
            drop(each);
            open.put(cx, levels.len(), holder)?;
            levels.push((Level { key, keys, at: 0 }, record));
            cx.assign(holder, value);
        }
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
            open.take(cx, levels.len(), holder)?;
        }
    }
}
