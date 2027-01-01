//! HTML tokenizer (HTML §13.2.5).
//!
//! Every construct that starts with `<` or `&` is read whole or not at all:
//! when the input so far ends inside one and more may come, the tokenizer
//! goes back to its start and waits. The states of the standard inside a tag,
//! comment or doctype are therefore positions in one function, not stored.

use crate::entities;
use std::borrow::Cow;

/// A start tag's attributes, in source order. A name written twice keeps
/// its first value and the later ones are dropped (HTML §13.2.5.33).
///
/// A list searched in order, which is fastest for the handful a tag has;
/// past `NAME_SET_FROM` attributes the names are also kept in a set, so a
/// tag with a hundred thousand of them is not a search of the list for
/// each one.
#[derive(Debug, Clone, Default)]
pub struct TagAttrs(Vec<(String, String)>, Option<std::collections::HashSet<String>>);

const NAME_SET_FROM: usize = 32;

impl PartialEq for TagAttrs {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Eq for TagAttrs {}

impl TagAttrs {
    fn push_first(&mut self, name: String, value: String) {
        let seen = match &self.1 {
            Some(names) => names.contains(&name),
            None => self.0.iter().any(|(n, _)| *n == name),
        };
        if seen {
            return;
        }
        if self.0.len() >= NAME_SET_FROM {
            let all = &self.0;
            self.1
                .get_or_insert_with(|| all.iter().map(|(n, _)| n.clone()).collect())
                .insert(name.clone());
        }
        self.0.push((name, value));
    }

    pub fn get(&self, name: &str) -> Option<&String> {
        if self.1.as_ref().is_some_and(|names| !names.contains(name)) {
            return None;
        }
        self.0.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    pub fn contains_key(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &String)> {
        self.0.iter().map(|(n, v)| (n, v))
    }

    pub(crate) fn into_vec(self) -> Vec<(String, String)> {
        self.0
    }
}

impl IntoIterator for TagAttrs {
    type Item = (String, String);
    type IntoIter = std::vec::IntoIter<(String, String)>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// Token types emitted by the tokenizer.
#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    /// DOCTYPE declaration. `None` is a missing name or identifier.
    Doctype {
        name: Option<String>,
        public_id: Option<String>,
        system_id: Option<String>,
        force_quirks: bool,
    },
    StartTag {
        name: String,
        attrs: TagAttrs,
        self_closing: bool,
    },
    EndTag {
        name: String,
    },
    /// A run of text, never empty. One run of the source may come as several.
    Characters(String),
    Comment(Comment),
    Eof,
}

/// A comment or, with a `target`, a processing instruction (`<?target data>`
/// in Chrome 148), which goes wherever a comment would.
#[derive(Debug, Clone, PartialEq)]
pub struct Comment {
    pub target: Option<String>,
    pub data: String,
}

impl Comment {
    fn token(data: &str) -> Token {
        Token::Comment(Comment { target: None, data: no_nulls(data).into_owned() })
    }
}

/// What the text the tokenizer is in may hold (the content states of
/// HTML §13.2.5; the tree builder switches between them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextState {
    Data,
    /// `title`, `textarea`: character references, no tags.
    RcData,
    /// `style` and the like: neither.
    RawText,
    ScriptData,
    /// Everything to the end of the file.
    PlainText,
    /// Inside `<![CDATA[` in foreign content.
    CData,
}

/// The state an HTML element's content is tokenized in.
pub(crate) fn content_state(tag_name: &str, scripting: bool) -> TextState {
    match tag_name {
        "title" | "textarea" => TextState::RcData,
        "style" | "xmp" | "iframe" | "noembed" | "noframes" => TextState::RawText,
        "noscript" if scripting => TextState::RawText,
        "script" => TextState::ScriptData,
        "plaintext" => TextState::PlainText,
        _ => TextState::Data,
    }
}

/// HTML tokenizer.
pub struct Tokenizer {
    /// The input not read yet starts at `pos`. Newlines are normalized.
    input: String,
    pos: usize,
    /// No more input will be fed.
    ended: bool,
    /// The last fed chunk ended in a CR: an LF that starts the next one is
    /// the same newline.
    after_cr: bool,
    state: TextState,
    /// The name an end tag must have to close RCDATA, RAWTEXT or script data.
    last_start_tag: String,
}

/// The outcome of reading one construct.
enum Read {
    Token(Token),
    /// Consumed input that makes no token.
    Nothing,
    /// The input ends inside it.
    Partial,
}

fn is_space(b: u8) -> bool {
    matches!(b, b'\t' | b'\n' | 0x0c | b' ')
}

/// Replace U+0000 with U+FFFD.
fn no_nulls(s: &str) -> Cow<'_, str> {
    if s.as_bytes().contains(&0) {
        Cow::Owned(s.replace('\0', "\u{fffd}"))
    } else {
        Cow::Borrowed(s)
    }
}

fn lower_name(s: &str) -> String {
    let mut name = no_nulls(s).into_owned();
    name.make_ascii_lowercase();
    name
}

fn starts_with_ignore_case(s: &[u8], prefix: &[u8]) -> bool {
    s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// `name` then a byte that ends a tag name, at the start of `s`.
fn is_named_tag(s: &[u8], name: &str) -> bool {
    starts_with_ignore_case(s, name.as_bytes()) && s.get(name.len()).is_some_and(|b| is_space(*b) || matches!(b, b'/' | b'>'))
}

/// The first byte from `from` on that `stop` takes.
fn until(bytes: &[u8], from: usize, stop: impl Fn(u8) -> bool) -> Option<usize> {
    bytes[from..].iter().position(|b| stop(*b)).map(|n| from + n)
}

/// `s` without the whitespace it starts with.
fn trim_space(s: &str) -> &str {
    s.trim_start_matches(['\t', '\n', '\u{c}', ' '])
}

/// The quoted string `s` starts with after whitespace: its value, what
/// follows it, and whether its quote is closed.
fn quoted(s: &str) -> Option<(String, &str, bool)> {
    let s = trim_space(s);
    let quote = s.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let inner = &s[1..];
    Some(match inner.find(quote) {
        Some(len) => (no_nulls(&inner[..len]).into_owned(), &inner[len + 1..], true),
        None => (no_nulls(inner).into_owned(), "", false),
    })
}

impl Tokenizer {
    /// A tokenizer over a whole document.
    pub fn new(input: &str) -> Self {
        let mut tokenizer = Self::streaming();
        tokenizer.feed(input);
        tokenizer.end();
        tokenizer
    }

    /// A tokenizer with no input yet: `feed` it, then `end` it.
    pub fn streaming() -> Self {
        Self {
            input: String::new(),
            pos: 0,
            ended: false,
            after_cr: false,
            state: TextState::Data,
            last_start_tag: String::new(),
        }
    }

    /// Append input, with its newlines normalized (HTML §13.2.3.5).
    pub fn feed(&mut self, mut text: &str) {
        if self.after_cr && !text.is_empty() {
            self.after_cr = false;
            text = text.strip_prefix('\n').unwrap_or(text);
        }
        if self.pos > 0 {
            self.input.drain(..self.pos);
            self.pos = 0;
        }
        if !text.as_bytes().contains(&b'\r') {
            self.input.push_str(text);
            return;
        }
        self.after_cr = text.ends_with('\r');
        self.input.reserve(text.len());
        let mut lines = text.split('\r');
        self.input.push_str(lines.next().unwrap_or(""));
        for line in lines {
            self.input.push('\n');
            self.input.push_str(line.strip_prefix('\n').unwrap_or(line));
        }
    }

    /// No more input will come.
    pub fn end(&mut self) {
        self.ended = true;
    }

    pub fn set_state(&mut self, state: TextState) {
        self.state = state;
    }

    pub(crate) fn state(&self) -> TextState {
        self.state
    }

    pub(crate) fn last_start_tag(&self) -> &str {
        &self.last_start_tag
    }

    /// The input not read yet: of `borrowed` when that is the input (`next_from`).
    pub(crate) fn unread<'a>(&'a self, borrowed: Option<&'a str>) -> &'a str {
        borrowed.unwrap_or(&self.input).get(self.pos..).unwrap_or("")
    }

    /// Nothing of a token has been read, not half a line end either.
    pub(crate) fn is_between_tokens(&self) -> bool {
        !self.after_cr && (self.pos >= self.input.len())
    }

    /// Take off the input not read yet, and whether it ends in a CR.
    pub(crate) fn take_unread(&mut self) -> (String, bool, bool) {
        let text = self.input.split_off(self.pos);
        self.input.clear();
        self.pos = 0;
        (text, std::mem::take(&mut self.after_cr), std::mem::take(&mut self.ended))
    }

    /// Put what `take_unread` gave behind the input there is now. Its line ends are normalized.
    pub(crate) fn put_back(&mut self, text: &str, after_cr: bool) {
        let text = if self.after_cr { text.strip_prefix('\n').unwrap_or(text) } else { text };
        self.input.push_str(text);
        // With nothing behind it, a CR at the end of what was written meanwhile is still the last character.
        self.after_cr = after_cr || (self.after_cr && text.is_empty());
    }

    /// The tag name that ends RCDATA, RAWTEXT or script data.
    pub fn set_last_start_tag(&mut self, name: &str) {
        self.last_start_tag.clear();
        self.last_start_tag.push_str(name);
    }

    /// The next token, or `None` when the input ends inside one and more may
    /// come. `foreign`: `<![CDATA[` opens a CDATA section here.
    pub fn next_token(&mut self, foreign: bool) -> Option<Token> {
        self.next_from(foreign, None)
    }

    /// Whole-document callers can supply one fixed, normalized input for the entire parse.
    pub(crate) fn next_from(&mut self, foreign: bool, borrowed: Option<&str>) -> Option<Token> {
        let input = borrowed.unwrap_or(&self.input);
        loop {
            let rest = &input[self.pos..];
            if rest.is_empty() {
                return self.ended.then_some(Token::Eof);
            }
            let (used, read) = match self.state {
                TextState::Data => self.data(rest, foreign),
                TextState::RcData | TextState::RawText | TextState::ScriptData => self.raw_text(rest),
                TextState::PlainText => (rest.len(), Read::Token(Token::Characters(no_nulls(rest).into_owned()))),
                TextState::CData => self.cdata(rest),
            };
            match read {
                Read::Partial if !self.ended => return None,
                // The end of the file inside a tag drops the tag; text and
                // comments never answer this once the input has ended.
                Read::Partial => self.pos = input.len(),
                Read::Nothing => {
                    self.pos += used;
                    if self.state == TextState::CData {
                        self.state = TextState::Data;
                    } else if input[..self.pos].ends_with("<![CDATA[") {
                        self.state = TextState::CData;
                    }
                }
                Read::Token(token) => {
                    self.pos += used;
                    match &token {
                        Token::StartTag { name, .. } => {
                            self.last_start_tag.clear();
                            self.last_start_tag.push_str(name);
                        }
                        Token::EndTag { .. } => self.state = TextState::Data,
                        _ => {}
                    }
                    return Some(token);
                }
            }
        }
    }

    /// The data state: a run of text, or the construct `rest` starts with.
    fn data(&self, rest: &str, foreign: bool) -> (usize, Read) {
        let bytes = rest.as_bytes();
        let mut text = String::new();
        let mut at = 0;
        loop {
            let run = until(bytes, at, |b| matches!(b, b'<' | b'&')).unwrap_or(bytes.len());
            text.push_str(&rest[at..run]);
            at = run;
            let next = bytes.get(at + 1).copied();
            match bytes.get(at) {
                None => break,
                Some(b'&') => match self.text_reference(rest, at, &mut text) {
                    Some(end) => at = end,
                    None => break,
                },
                // `<`
                Some(_) => match next {
                    Some(b) if b.is_ascii_alphabetic() || matches!(b, b'!' | b'?') => {
                        if text.is_empty() {
                            return self.markup(rest, foreign);
                        }
                        break;
                    }
                    Some(b'/') if bytes.len() > 2 + at => {
                        if text.is_empty() {
                            return self.markup(rest, foreign);
                        }
                        break;
                    }
                    None | Some(b'/') if !self.ended => break,
                    _ => {
                        text.push('<');
                        at += 1;
                    }
                },
            }
        }
        if text.is_empty() {
            return (0, Read::Partial);
        }
        (at, Read::Token(Token::Characters(text)))
    }

    /// Decode the reference at `rest[at]` (an `&`) into `text`. Returns the
    /// index after it, or `None` when it may go on in input still to come.
    fn text_reference(&self, rest: &str, at: usize, text: &mut String) -> Option<usize> {
        let after = &rest[at + 1..];
        if !self.ended && after.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'#') {
            return None;
        }
        let mut numeric = [0; 4];
        let (used, value) = entities::reference(after.chars(), false, &mut numeric);
        text.push_str(value);
        Some(at + 1 + used)
    }

    /// The construct `rest` starts with: `<` and a letter, `/`, `!` or `?`.
    fn markup(&self, rest: &str, foreign: bool) -> (usize, Read) {
        match rest.as_bytes()[1] {
            b'/' => match rest.as_bytes()[2] {
                b'>' => (3, Read::Nothing),
                b if b.is_ascii_alphabetic() => self.tag(rest, 2, true),
                _ => self.bogus_comment(rest, 2),
            },
            b'!' => {
                let after = &rest[2..];
                if after.starts_with("--") {
                    self.comment(rest)
                } else if starts_with_ignore_case(after.as_bytes(), b"doctype") {
                    self.doctype(rest)
                } else if foreign && after.starts_with("[CDATA[") {
                    (9, Read::Nothing)
                } else {
                    self.bogus_comment(rest, 2)
                }
            }
            b'?' => self.processing_instruction(rest),
            _ => self.tag(rest, 1, false),
        }
    }

    /// A tag whose name starts at `at`.
    fn tag(&self, rest: &str, mut at: usize, end_tag: bool) -> (usize, Read) {
        const PARTIAL: (usize, Read) = (0, Read::Partial);
        let bytes = rest.as_bytes();
        let Some(name_end) = until(bytes, at, |b| is_space(b) || matches!(b, b'/' | b'>')) else { return PARTIAL };
        let name = lower_name(&rest[at..name_end]);
        at = name_end;
        let mut attrs = TagAttrs::default();
        let mut self_closing = false;
        loop {
            let Some(next) = until(bytes, at, |b| !is_space(b)) else { return PARTIAL };
            at = next;
            match bytes[at] {
                b'>' => break,
                b'/' => {
                    match bytes.get(at + 1) {
                        None => return PARTIAL,
                        Some(b'>') => self_closing = true,
                        _ => {}
                    }
                    at += 1;
                    if self_closing {
                        break;
                    }
                    continue;
                }
                _ => {}
            }
            // A `=` that starts the name is part of it.
            let Some(name_end) = until(bytes, at + 1, |b| is_space(b) || matches!(b, b'/' | b'>' | b'=')) else {
                return PARTIAL;
            };
            let attr_name = &rest[at..name_end];
            let Some(next) = until(bytes, name_end, |b| !is_space(b)) else { return PARTIAL };
            at = next;
            let mut value = String::new();
            if bytes[at] == b'=' {
                let Some(next) = until(bytes, at + 1, |b| !is_space(b)) else { return PARTIAL };
                at = next;
                match bytes[at] {
                    b'>' => {}
                    quote @ (b'"' | b'\'') => {
                        let Some(len) = bytes[at + 1..].iter().position(|b| *b == quote) else { return PARTIAL };
                        value = attribute_value(&rest[at + 1..at + 1 + len]);
                        at += len + 2;
                    }
                    _ => {
                        let Some(end) = until(bytes, at, |b| is_space(b) || b == b'>') else { return PARTIAL };
                        value = attribute_value(&rest[at..end]);
                        at = end;
                    }
                }
            }
            if !end_tag {
                attrs.push_first(lower_name(attr_name), value);
            }
        }
        let token = if end_tag { Token::EndTag { name } } else { Token::StartTag { name, attrs, self_closing } };
        (at + 1, Read::Token(token))
    }

    /// `<?` at the start of `rest`, as Chrome 148 reads it: a processing
    /// instruction when a name of letters, digits and `-` follows, else a
    /// comment: `<?lit$1$>` is one whose data is `?lit$1$`, and `<?xml ...>`
    /// and `<?xml-stylesheet ...>` are too.
    fn processing_instruction(&self, rest: &str) -> (usize, Read) {
        let body = &rest[2..];
        let name_len = until(body.as_bytes(), 0, |b| !b.is_ascii_alphanumeric() && b != b'-').unwrap_or(body.len());
        let (name, after) = body.split_at(name_len);
        let named = name.starts_with(|c: char| c.is_ascii_alphabetic())
            && after.as_bytes().first().is_none_or(|b| is_space(*b) || matches!(b, b'?' | b'>'));
        if body.is_empty() {
            return (0, Read::Partial);
        }
        if !named || name.eq_ignore_ascii_case("xml") || name.eq_ignore_ascii_case("xml-stylesheet") {
            return self.bogus_comment(rest, 1);
        }
        // The end of the file inside one drops it.
        let Some(len) = after.find('>') else { return (0, Read::Partial) };
        let data = trim_space(&after[..len]);
        let data = no_nulls(data.strip_suffix('?').unwrap_or(data)).into_owned();
        (2 + name_len + len + 1, Read::Token(Token::Comment(Comment { target: Some(name.to_ascii_lowercase()), data })))
    }

    /// Everything up to the first `>` or the end of the file.
    fn bogus_comment(&self, rest: &str, from: usize) -> (usize, Read) {
        let (data, used) = match rest[from..].find('>') {
            Some(len) => (&rest[from..from + len], from + len + 1),
            None if self.ended => (&rest[from..], rest.len()),
            None => return (0, Read::Partial),
        };
        (used, Read::Token(Comment::token(data)))
    }

    /// `<!--` at the start of `rest`.
    fn comment(&self, rest: &str) -> (usize, Read) {
        let body = &rest[4..];
        let comment = |data: &str, used: usize| (used, Read::Token(Comment::token(data)));
        for abrupt in [">", "->"] {
            if body.starts_with(abrupt) {
                return comment("", 4 + abrupt.len());
            }
        }
        // `-->` or `--!>`, whichever is first.
        let mut from = 0;
        while let Some(dashes) = body[from..].find("--").map(|n| from + n) {
            for close in [">", "!>"] {
                if body[dashes + 2..].starts_with(close) {
                    return comment(&body[..dashes], 4 + dashes + 2 + close.len());
                }
            }
            from = dashes + 1;
        }
        if !self.ended {
            return (0, Read::Partial);
        }
        let data = ["--!", "--", "-"].iter().find_map(|end| body.strip_suffix(*end)).unwrap_or(body);
        comment(data, rest.len())
    }

    /// `<!doctype` at the start of `rest`. A `>` ends it even in a quoted
    /// identifier.
    fn doctype(&self, rest: &str) -> (usize, Read) {
        let body = &rest[9..];
        let (body, used, eof) = match body.find('>') {
            Some(len) => (&body[..len], 9 + len + 1, false),
            None if self.ended => (body, rest.len(), true),
            None => return (0, Read::Partial),
        };
        let body = trim_space(body);
        let name_len = until(body.as_bytes(), 0, is_space).unwrap_or(body.len());
        let name = (name_len > 0).then(|| lower_name(&body[..name_len]));
        let mut force_quirks = eof || name.is_none();
        let (mut public_id, mut system_id) = (None, None);
        let after = trim_space(&body[name_len..]);
        let public = starts_with_ignore_case(after.as_bytes(), b"public");
        if public || starts_with_ignore_case(after.as_bytes(), b"system") {
            let mut ids = &after[6..];
            if public {
                match quoted(ids) {
                    Some((id, rest, closed)) => {
                        public_id = Some(id);
                        force_quirks |= !closed;
                        ids = trim_space(rest);
                    }
                    None => force_quirks = true,
                }
            }
            if !force_quirks || eof {
                match quoted(ids) {
                    Some((id, rest, closed)) => {
                        system_id = Some(id);
                        force_quirks |= !closed;
                        // Text after the system identifier is ignored, even
                        // when the file ends in it.
                        if eof && closed && !trim_space(rest).is_empty() {
                            force_quirks = false;
                        }
                    }
                    // A public identifier alone is complete.
                    None => force_quirks |= !public || !ids.is_empty(),
                }
            }
        } else if !after.is_empty() {
            force_quirks = true;
        }
        (used, Read::Token(Token::Doctype { name, public_id, system_id, force_quirks }))
    }

    /// RCDATA, RAWTEXT or script data, up to its end tag.
    fn raw_text(&self, rest: &str) -> (usize, Read) {
        let end = if self.state == TextState::ScriptData {
            self.script_end(rest)
        } else {
            self.named_end_tag(rest)
        };
        if end == Some(0) {
            return self.tag(rest, 2, true);
        }
        let len = match end {
            Some(at) => at,
            None if self.ended => rest.len(),
            None => match self.sure_text(rest) {
                0 => return (0, Read::Partial),
                len => len,
            },
        };
        let text = no_nulls(&rest[..len]);
        let text = if self.state == TextState::RcData { entities::decode(&text) } else { text.into_owned() };
        (len, Read::Token(Token::Characters(text)))
    }

    /// How much of `rest`, which has no end tag, is text whatever comes after it: not the beginning of the end tag, or
    /// of a reference. A script's text waits for its end tag: where that is depends on all of it.
    fn sure_text(&self, rest: &str) -> usize {
        if self.state == TextState::ScriptData {
            return 0;
        }
        // In bytes: what follows the `<` may be a character of several.
        let begins_end_tag = |tail: &[u8]| match tail {
            [b'<'] => true,
            [b'<', b'/', name @ ..] => starts_with_ignore_case(self.last_start_tag.as_bytes(), name),
            _ => false,
        };
        let sure = rest.rfind('<').filter(|at| begins_end_tag(&rest.as_bytes()[*at..])).unwrap_or(rest.len());
        let reference = rest[..sure].rfind('&').filter(|_| self.state == TextState::RcData);
        reference.filter(|at| rest[at + 1..sure].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'#')).unwrap_or(sure)
    }

    /// Where `</name` for the last start tag is in `rest`.
    fn named_end_tag(&self, rest: &str) -> Option<usize> {
        if self.last_start_tag.is_empty() {
            return None;
        }
        let mut from = 0;
        while let Some(at) = rest[from..].find("</").map(|n| from + n) {
            if is_named_tag(&rest.as_bytes()[at + 2..], &self.last_start_tag) {
                return Some(at);
            }
            from = at + 2;
        }
        None
    }

    /// `named_end_tag` for script data, where `<!--` hides a nested
    /// `<script>...</script>` (the escaped states, §13.2.5.15 to .31).
    fn script_end(&self, rest: &str) -> Option<usize> {
        #[derive(PartialEq)]
        enum Escape {
            None,
            Escaped,
            Double,
        }
        let bytes = rest.as_bytes();
        let mut escape = Escape::None;
        let mut at = 0;
        // The first byte that a `-->` can use: `<!-->` is one.
        let mut comment_from = 0;
        while let Some(next) = until(bytes, at, |b| matches!(b, b'<' | b'>')) {
            at = next + 1;
            if bytes[next] == b'>' {
                if escape != Escape::None && next >= comment_from + 2 && &bytes[next - 2..next] == b"--" {
                    escape = Escape::None;
                }
                continue;
            }
            let after = &bytes[at..];
            match escape {
                Escape::None if after.starts_with(b"!--") => {
                    escape = Escape::Escaped;
                    comment_from = at + 1;
                    at += 3;
                }
                Escape::None | Escape::Escaped
                    if after.first() == Some(&b'/') && !self.last_start_tag.is_empty() && is_named_tag(&after[1..], &self.last_start_tag) =>
                {
                    return Some(next);
                }
                Escape::Escaped if is_named_tag(after, "script") => {
                    escape = Escape::Double;
                    at += "script".len() + 1;
                }
                Escape::Double if after.first() == Some(&b'/') && is_named_tag(&after[1..], "script") => {
                    escape = Escape::Escaped;
                    at += "/script".len() + 1;
                }
                _ => {}
            }
        }
        None
    }

    /// A CDATA section's text, then its `]]>`.
    fn cdata(&self, rest: &str) -> (usize, Read) {
        match rest.find("]]>") {
            Some(0) => (3, Read::Nothing),
            Some(len) => (len, Read::Token(Token::Characters(rest[..len].to_string()))),
            None if self.ended => (rest.len(), Read::Token(Token::Characters(rest.to_string()))),
            None => (0, Read::Partial),
        }
    }
}

/// An attribute's value: references decoded, U+0000 replaced.
fn attribute_value(source: &str) -> String {
    let source = no_nulls(source);
    if source.as_bytes().contains(&b'&') {
        entities::decode_attribute(&source)
    } else {
        source.into_owned()
    }
}

/// Tokenize HTML input on its own, with no tree builder to switch states: a
/// start tag that holds text switches to its state.
pub fn tokenize(input: &str) -> Vec<Token> {
    tokenize_scripted(input, false)
}

/// `tokenize` with the scripting flag: when it is on, the contents of
/// `<noscript>` are raw text (HTML §13.2.6.4.4, §13.2.6.4.7).
pub fn tokenize_scripted(input: &str, scripting: bool) -> Vec<Token> {
    let mut tokenizer = Tokenizer::new(input);
    let mut tokens = Vec::new();
    while let Some(token) = tokenizer.next_token(false) {
        if let Token::StartTag { name, .. } = &token {
            tokenizer.set_state(content_state(name, scripting));
        }
        let done = token == Token::Eof;
        tokens.push(token);
        if done {
            break;
        }
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    /// R1 LOW: a start tag with 100,000 attributes (a 1.5 MB tag) is read
    /// in linear time, source order kept, the first value of a duplicate
    /// kept.
    #[test]
    fn a_start_tag_with_a_hundred_thousand_attributes_is_linear() {
        let mut html = String::from("<div");
        for i in 0..100_000 {
            html.push_str(&format!(" data-a{i}=v"));
        }
        html.push_str(" data-a7=later>");
        let started = std::time::Instant::now();
        let tokens = tokenize(&html);
        let took = started.elapsed();
        let Token::StartTag { attrs, .. } = &tokens[0] else { panic!("a start tag") };
        assert_eq!(attrs.len(), 100_000);
        assert_eq!(attrs.get("data-a7").map(String::as_str), Some("v"));
        assert_eq!(attrs.iter().next().map(|(n, _)| n.as_str()), Some("data-a0"));
        assert!(took < std::time::Duration::from_secs(5), "took {took:?}");
    }

    #[test]
    fn test_simple_tag() {
        let tokens = tokenize("<div></div>");
        assert!(matches!(tokens[0], Token::StartTag { ref name, .. } if name == "div"));
        assert!(matches!(tokens[1], Token::EndTag { ref name } if name == "div"));
    }

    #[test]
    fn test_self_closing_tag() {
        let tokens = tokenize("<br/>");
        assert!(matches!(
            tokens[0],
            Token::StartTag { ref name, self_closing: true, .. } if name == "br"
        ));
    }

    #[test]
    fn test_attributes() {
        let tokens = tokenize("<div id=\"test\" class=\"foo\"></div>");
        if let Token::StartTag { name, attrs, .. } = &tokens[0] {
            assert_eq!(name, "div");
            assert_eq!(attrs.get("id"), Some(&"test".to_string()));
            assert_eq!(attrs.get("class"), Some(&"foo".to_string()));
        } else {
            panic!("Expected StartTag");
        }
    }

    #[test]
    fn test_text_content() {
        let tokens = tokenize("<p>Hello World</p>");
        assert!(matches!(tokens[0], Token::StartTag { ref name, .. } if name == "p"));
        assert_eq!(tokens[1], Token::Characters("Hello World".into()));
    }

    #[test]
    fn test_comment() {
        let tokens = tokenize("<!-- comment -->");
        assert!(matches!(tokens[0], Token::Comment(ref c) if c.data == " comment "));
    }

    /// `<?` is a bogus comment. The `?` is part of the data (HTML tokenizer:
    /// reconsume in the bogus comment state). Lit writes `<?lit$â€¦$>` and
    /// matches the comment data `?lit$â€¦$`.
    #[test]
    fn test_question_mark_bogus_comment_keeps_the_question_mark() {
        let tokens = tokenize("<?lit$1$><slot name=\"title\"></slot>");
        assert!(matches!(tokens[0], Token::Comment(ref c) if c.data == "?lit$1$" && c.target.is_none()), "{tokens:?}");
        assert!(matches!(tokens[1], Token::StartTag { ref name, .. } if name == "slot"));
    }

    #[test]
    fn test_doctype() {
        let tokens = tokenize("<!DOCTYPE html>");
        assert!(matches!(
            tokens[0],
            Token::Doctype { name: Some(ref name), .. } if name == "html"
        ));
    }

    #[test]
    fn test_entity_in_attribute() {
        let tokens = tokenize("<a href=\"?foo=1&amp;bar=2\"></a>");
        if let Token::StartTag { attrs, .. } = &tokens[0] {
            assert_eq!(attrs.get("href"), Some(&"?foo=1&bar=2".to_string()));
        } else {
            panic!("Expected StartTag");
        }
    }

    #[test]
    fn test_malformed_tag() {
        let tokens = tokenize("<div<p>");
        // Should recover gracefully
        assert!(!tokens.is_empty());
    }

    #[test]
    fn test_empty_input() {
        let tokens = tokenize("");
        assert!(matches!(tokens[0], Token::Eof));
    }

    #[test]
    fn test_unquoted_attribute_value() {
        let tokens = tokenize("<div class=test>");
        if let Token::StartTag { attrs, .. } = &tokens[0] {
            assert_eq!(attrs.get("class"), Some(&"test".to_string()));
        } else {
            panic!("Expected StartTag");
        }
    }

    #[test]
    fn test_nested_tags() {
        let tokens = tokenize("<div><span><b>text</b></span></div>");
        let tag_names: Vec<String> = tokens
            .iter()
            .filter_map(|t| match t {
                Token::StartTag { name, .. } => Some(name.clone()),
                Token::EndTag { name } => Some(name.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(tag_names, vec!["div", "span", "b", "b", "span", "div"]);
    }

    #[test]
    fn test_multiple_attributes() {
        let tokens = tokenize("<input type=\"text\" name=\"foo\" value=\"bar\" disabled>");
        if let Token::StartTag { attrs, .. } = &tokens[0] {
            assert_eq!(attrs.len(), 4);
            assert_eq!(attrs.get("type"), Some(&"text".to_string()));
            assert_eq!(attrs.get("name"), Some(&"foo".to_string()));
            assert_eq!(attrs.get("value"), Some(&"bar".to_string()));
            assert_eq!(attrs.get("disabled"), Some(&"".to_string()));
        } else {
            panic!("Expected StartTag");
        }
    }

    /// The text between a start tag and `</name>`, and the tag names seen.
    fn content_and_tags(html: &str) -> (String, Vec<String>) {
        let tokens = tokenize(html);
        let text = tokens
            .iter()
            .filter_map(|t| match t {
                Token::Characters(c) => Some(c.as_str()),
                _ => None,
            })
            .collect();
        let tags = tokens
            .iter()
            .filter_map(|t| match t {
                Token::StartTag { name, .. } => Some(name.clone()),
                Token::EndTag { name } => Some(format!("/{name}")),
                _ => None,
            })
            .collect();
        (text, tags)
    }

    #[test]
    fn a_script_with_attributes_is_script_data() {
        // google.com's first inline script: `a<w.length` read as a tag cut
        // it to 73 of 303 bytes.
        let js = "for(var a=0;a<w.length;a+=2)x='</div><b>'+a";
        for open in [
            r#"<script nonce="cx5R">"#,
            "<script nonce='cx5R'>",
            "<script nonce=cx5R>",
            "<script async>",
            "<script async >",
            "<script type=\"text/javascript\" defer>",
        ] {
            let (text, tags) = content_and_tags(&format!("{open}{js}</script><p>"));
            assert_eq!(text, js, "{open}");
            assert_eq!(tags, vec!["script", "/script", "p"], "{open}");
        }
    }

    #[test]
    fn rawtext_and_rcdata_with_attributes() {
        let (text, tags) = content_and_tags("<style media=\"all\">a<b{}</style>");
        assert_eq!(text, "a<b{}");
        assert_eq!(tags, vec!["style", "/style"]);

        let (text, tags) = content_and_tags("<textarea name=q><b>&amp;</textarea>");
        assert_eq!(text, "<b>&", "RCDATA decodes entities but makes no tags");
        assert_eq!(tags, vec!["textarea", "/textarea"]);
    }

    /// Every state survives the input coming in pieces.
    #[test]
    fn input_in_pieces_gives_the_same_tokens() {
        let html = "<!DOCTYPE html PUBLIC 'a' \"b\">\r\n<p a=1 b='&amp;x' c>a&lt;b &notit; &#x41;\r</p x>\r\n<!-- a - -- b --><?pi?></>\
            <script>a<b<!--<script>x</script>-->'</scr'</script ><title>t&amp;</b></title><style>a<b</style>1 < 2</";
        let join = |tokens: Vec<Token>| {
            let mut joined: Vec<Token> = Vec::new();
            for token in tokens {
                match (joined.last_mut(), token) {
                    (Some(Token::Characters(a)), Token::Characters(b)) => a.push_str(&b),
                    (_, token) => joined.push(token),
                }
            }
            joined
        };
        let whole = join(tokenize(html));
        for size in [1, 2, 3, 7] {
            let mut tokenizer = Tokenizer::streaming();
            let mut tokens = Vec::new();
            let mut pull = |tokenizer: &mut Tokenizer| {
                while let Some(token) = tokenizer.next_token(false) {
                    if let Token::StartTag { name, .. } = &token {
                        tokenizer.set_state(content_state(name, false));
                    }
                    let done = token == Token::Eof;
                    tokens.push(token);
                    if done {
                        break;
                    }
                }
            };
            for piece in html.as_bytes().chunks(size) {
                tokenizer.feed(std::str::from_utf8(piece).unwrap());
                pull(&mut tokenizer);
            }
            tokenizer.end();
            pull(&mut tokenizer);
            assert_eq!(join(tokens), whole, "in pieces of {size}");
        }
    }

    #[test]
    fn a_tag_the_file_ends_in_is_dropped() {
        for html in ["<div/", "<div /", "<br/", "<img src=a /", "<a href='x", "</div", "<div a=", "<div a"] {
            assert_eq!(tokenize(html), [Token::Eof], "{html}");
        }
        assert_eq!(tokenize("<")[0], Token::Characters("<".into()));
        assert_eq!(tokenize("</")[0], Token::Characters("</".into()));
    }

    #[test]
    fn a_solidus_inside_a_tag_separates_attributes() {
        let tokens = tokenize("<div/id=1/ class=x/>");
        let Token::StartTag { attrs, self_closing, .. } = &tokens[0] else { panic!("a start tag") };
        assert_eq!(attrs.get("id").map(String::as_str), Some("1/"));
        assert_eq!(attrs.get("class").map(String::as_str), Some("x/"));
        assert!(!self_closing);
    }
}
