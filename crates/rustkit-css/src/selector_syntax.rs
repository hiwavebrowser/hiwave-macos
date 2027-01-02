//! Whether a text is a selector list at all: the grammar of Selectors 4 §17, as Chrome 148 takes it
//! (docs/diagnostics/2026-12-31/invalid_selectors). The engine knows which pseudo-classes it can decide; what is wrong
//! otherwise (`[`, `a >`, `.1a`, `[a!=b]`, `:not(.a)b`) is found here. A script's query throws for both, and a style rule
//! has no effect.
use std::borrow::Cow;

/// How deep brackets may nest: a level is a call of the parser's.
pub const NESTING_CAP: usize = 32;

/// The rules of a sheet, in their places. One whose selector is none (Selectors 4 §3.9) declares nothing.
pub(crate) fn without_invalid(rules: Vec<rustkit_cssparser::RuleAst>) -> impl Iterator<Item = rustkit_cssparser::RuleAst> {
    rules.into_iter().map(|mut rule| {
        if !rule.selector.trim_start().starts_with('@') && !is_selector_list(&rule.selector) {
            rule.declarations.clear();
        }
        rule
    })
}

pub fn is_selector_list(text: &str) -> bool {
    let mut parser = Parser { rest: text, next: Token::End, depth: 0 };
    parser.advance();
    parser.list(Within::default()) && parser.next == Token::End
}

/// `text` without the white space around it. One that a backslash at the end escapes stays.
pub fn trim(text: &str) -> &str {
    let text = text.trim_start_matches(is_space);
    let end = text.trim_end_matches(is_space).len();
    let backslashes = text[..end].bytes().rev().take_while(|b| *b == b'\\').count();
    let escaped = if backslashes % 2 == 1 { text[end..].chars().next().map_or(0, char::len_utf8) } else { 0 };
    &text[..end + escaped]
}

#[derive(Clone, PartialEq)]
enum Token<'a> {
    Ident(Cow<'a, str>),
    /// A name with its `(`.
    Function(Cow<'a, str>),
    /// `#` and what follows; whether that is an identifier.
    Hash(bool),
    Text,
    /// A number, and its unit or `%`.
    Number(&'a str, Cow<'a, str>),
    Space,
    Char(char),
    /// What no selector has in it: a string that a line's end breaks off, `-->` and `<!--`.
    Bad,
    End,
}

/// What a selector may have where it stands.
#[derive(Clone, Copy, Default)]
struct Within {
    /// Pseudo-elements may not.
    no_elements: bool,
    /// `:has()` does not nest.
    in_has: bool,
    /// One compound only: `:host(a)`.
    compound: bool,
    /// One selector only: `:host(a)` again.
    single: bool,
    /// Each may begin with a combinator, as in `:has(> a)`.
    relative: bool,
}

/// Which pseudo-classes may follow a pseudo-element.
#[derive(Clone, Copy, PartialEq)]
enum After {
    /// None but `:is()` and `:where()`, and this one.
    Only(&'static str),
    /// Not those two either: `::slotted()`, `::column`.
    Never,
    UserAction,
    /// `::scroll-marker`, `::scroll-marker-group` and `::scroll-button()`.
    ScrollMarker,
    ScrollMarkers,
    ScrollButton,
    ScrollBar,
    /// All that do not ask where the element is in its tree: `::part()`.
    Element,
}

const USER_ACTION: [&str; 5] = ["hover", "active", "focus", "focus-visible", "focus-within"];
/// The first five are other elements' too.
const SCROLL_BAR: [&str; 15] = [
    "hover", "active", "enabled", "disabled", "window-inactive", "horizontal", "vertical", "decrement", "increment", "start", "end", "double-button",
    "single-button", "no-button", "corner-present",
];
/// Those without arguments; `:before` and the like are elements.
const CLASSES: [&str; 70] = [
    "-internal-autofill-previewed", "-webkit-any-link", "-webkit-autofill", "-webkit-drag", "-webkit-full-page-media", "-webkit-full-screen",
    "-webkit-full-screen-ancestor", "active", "active-view-transition", "any-link", "autofill", "checked", "corner-present", "current", "decrement",
    "default", "defined", "disabled", "double-button", "empty", "enabled", "end", "first-child", "first-of-type", "focus", "focus-visible",
    "focus-within", "fullscreen", "future", "horizontal", "host", "hover", "in-range", "increment", "indeterminate", "interest-source",
    "interest-target", "invalid", "last-child", "last-of-type", "link", "modal", "no-button", "only-child", "only-of-type", "open", "optional",
    "out-of-range", "past", "picture-in-picture", "placeholder-shown", "popover-open", "read-only", "read-write", "required", "root", "scope",
    "single-button", "start", "target", "target-after", "target-before", "target-current", "user-invalid", "user-valid", "valid", "vertical",
    "visited", "window-inactive", "xr-overlay",
];
const STRUCTURE: [&str; 15] = [
    "first-child", "last-child", "only-child", "first-of-type", "last-of-type", "only-of-type", "nth-child", "nth-last-child", "nth-of-type",
    "nth-last-of-type", "empty", "root", "scope", "has", "host",
];

impl After {
    fn takes(self, class: &str) -> bool {
        match self {
            After::Never => false,
            _ if matches!(class, "is" | "where") => true,
            After::Only(one) => class == one,
            After::UserAction => USER_ACTION.contains(&class),
            After::ScrollMarker => USER_ACTION.contains(&class) || class == "target-current",
            After::ScrollMarkers => matches!(class, "hover" | "focus-within"),
            After::ScrollButton => USER_ACTION.contains(&class) || matches!(class, "enabled" | "disabled"),
            After::ScrollBar => SCROLL_BAR.contains(&class),
            After::Element => !STRUCTURE.contains(&class) && !SCROLL_BAR[5..].contains(&class),
        }
    }

    /// Whether the pseudo-element `name` may stand after this one, which is `of`.
    fn takes_element(self, of: &str, name: &str) -> bool {
        match (self, of) {
            (After::Element, _) => !matches!(name, "part" | "slotted"),
            (_, "column") => name == "scroll-marker",
            (After::Never, _) => matches!(
                name,
                "before" | "after" | "marker" | "placeholder" | "file-selector-button" | "backdrop" | "permission-icon" | "interest-hint" | "checkmark" | "picker-icon"
            ),
            (_, "before" | "after") => name == "marker",
            _ => false,
        }
    }
}

/// A pseudo-element, and what may stand after it.
type Element = (After, String);

struct Parser<'a> {
    rest: &'a str,
    next: Token<'a>,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn advance(&mut self) {
        self.next = self.token();
    }

    /// Goes past the token when it is this character.
    fn eat(&mut self, c: char) -> bool {
        let there = self.next == Token::Char(c);
        if there {
            self.advance();
        }
        there
    }

    fn space(&mut self) -> bool {
        let there = self.next == Token::Space;
        while self.next == Token::Space {
            self.advance();
        }
        there
    }

    /// The end of a bracket, which the end of the text closes as well (CSS Syntax §5.4.8).
    fn close(&mut self, c: char) -> bool {
        self.space();
        self.next == Token::End || self.eat(c)
    }

    /// Runs `inner` between a bracket that is open and its end.
    fn within(&mut self, inner: impl FnOnce(&mut Self) -> bool) -> bool {
        self.depth += 1;
        let fits = self.depth <= NESTING_CAP && inner(self) && self.close(')');
        self.depth -= 1;
        fits
    }

    // ---- selectors ----

    fn list(&mut self, within: Within) -> bool {
        loop {
            self.space();
            if within.relative && matches!(self.next, Token::Char('>' | '+' | '~')) {
                self.advance();
                self.space();
            }
            if !self.complex(within) {
                return false;
            }
            self.space();
            if within.single || !self.eat(',') {
                return true;
            }
        }
    }

    fn complex(&mut self, within: Within) -> bool {
        loop {
            let Some(element) = self.compound(within) else { return false };
            let mut combined = self.space();
            if matches!(self.next, Token::Char('>' | '+' | '~')) {
                self.advance();
                self.space();
                combined = true;
            } else if matches!(self.next, Token::End | Token::Char(',' | ')')) {
                return true;
            }
            if !combined || element || within.compound {
                return false;
            }
        }
    }

    /// One compound selector, which has something in it: whether it ends in a pseudo-element. `None`: it is not one.
    fn compound(&mut self, within: Within) -> Option<bool> {
        let mut some = self.type_selector()?;
        let mut element: Option<Element> = None;
        loop {
            match &self.next {
                Token::Hash(true) | Token::Char('&') if element.is_none() => self.advance(),
                Token::Char('.') if element.is_none() => {
                    self.advance();
                    self.ident()?;
                }
                Token::Char('[') if element.is_none() => {
                    self.advance();
                    self.attribute().then_some(())?;
                }
                Token::Char(':') => {
                    self.advance();
                    let double = self.eat(':');
                    element = self.pseudo(double, element, within)?;
                }
                _ => return some.then_some(element.is_some()),
            }
            some = true;
        }
    }

    /// `a`, `*`, `|a`, `*|a`: whether there is one. A script declares no prefix, so there is no `b|a`.
    fn type_selector(&mut self) -> Option<bool> {
        let any = self.next == Token::Char('*');
        let named = any || matches!(self.next, Token::Ident(_));
        if named {
            self.advance();
        }
        if !self.eat('|') {
            return Some(named);
        }
        if named && !any || !(self.next == Token::Char('*') || matches!(self.next, Token::Ident(_))) {
            return None;
        }
        self.advance();
        Some(true)
    }

    fn ident(&mut self) -> Option<Cow<'a, str>> {
        let Token::Ident(name) = &self.next else { return None };
        let name = name.clone();
        self.advance();
        Some(name)
    }

    /// What follows a `[`.
    fn attribute(&mut self) -> bool {
        self.space();
        let any = self.eat('*');
        if !any && !matches!(self.next, Token::Ident(_) | Token::Char('|')) {
            return false;
        }
        let named = !any && self.ident().is_some();
        // `|=` is an operator.
        let mut operator = !any && named && self.next == Token::Char('|') && self.rest.starts_with('=');
        if !operator && self.eat('|') {
            if named || self.ident().is_none() {
                return false;
            }
        } else if any {
            return false;
        }
        self.space();
        operator |= matches!(self.next, Token::Char('~' | '|' | '^' | '$' | '*')) && self.rest.starts_with('=');
        if operator {
            self.advance();
        }
        if !self.eat('=') {
            return self.close(']');
        }
        self.space();
        if !matches!(self.next, Token::Ident(_) | Token::Text) {
            return false;
        }
        self.advance();
        self.space();
        if let Token::Ident(flag) = &self.next {
            if !flag.eq_ignore_ascii_case("i") {
                return false;
            }
            self.advance();
        }
        self.close(']')
    }

    /// What follows a `:`, or a `::` when it is `double`. `before`: the pseudo-element it stands after; the answer is the one
    /// that what comes next does.
    fn pseudo(&mut self, double: bool, before: Option<Element>, within: Within) -> Option<Option<Element>> {
        let (name, function) = match &self.next {
            Token::Ident(name) => (name.to_ascii_lowercase(), false),
            Token::Function(name) => (name.to_ascii_lowercase(), true),
            _ => return None,
        };
        self.advance();
        let legacy = !function && matches!(name.as_str(), "before" | "after" | "first-line" | "first-letter");
        if !(double || legacy) {
            let place = before.as_ref().map(|(after, _)| *after);
            let fits = place.is_none_or(|after| after.takes(&name) || after != After::Never && name == "not");
            return (fits && self.class(&name, function, place, within)).then_some(before);
        }
        let follows = before.is_none_or(|(after, of)| after.takes_element(&of, &name));
        let after = if follows && !within.no_elements { self.element(&name, function)? } else { return None };
        Some(Some((after, name)))
    }

    /// The pseudo-class `name`, up to the end of its arguments.
    fn class(&mut self, name: &str, function: bool, place: Option<After>, within: Within) -> bool {
        let inner = Within { no_elements: true, in_has: within.in_has, ..Within::default() };
        if !function {
            return CLASSES.contains(&name);
        }
        match name {
            "is" | "where" => self.forgiving(),
            "not" => match place {
                Some(after) => self.within(|p| p.classes(after, inner)),
                None => self.within(|p| p.list(inner)),
            },
            "-webkit-any" => self.within(|p| p.list(Within { compound: true, ..inner })),
            "host" | "host-context" => self.within(|p| p.list(Within { compound: true, single: true, ..inner })),
            "has" => !within.in_has && self.within(|p| p.list(Within { in_has: true, relative: true, ..inner })),
            "nth-child" | "nth-last-child" => self.within(|p| p.nth(Some(Within { no_elements: false, ..inner }))),
            "nth-of-type" | "nth-last-of-type" => self.within(|p| p.nth(None)),
            "lang" | "dir" | "state" => self.within(|p| p.names(false) == 1),
            "active-view-transition-type" => self.within(|p| p.names(true) > 0),
            _ => false,
        }
    }

    /// The list of a `:not()` that stands after a pseudo-element: classes that may stand there too.
    fn classes(&mut self, after: After, within: Within) -> bool {
        loop {
            self.space();
            loop {
                if !self.eat(':') {
                    return false;
                }
                let place = Some((after, String::new()));
                if self.pseudo(false, place, within).is_none() {
                    return false;
                }
                if self.next != Token::Char(':') {
                    break;
                }
            }
            self.space();
            if !self.eat(',') {
                return true;
            }
        }
    }

    /// The pseudo-element `name`, up to the end of its arguments: what may follow it.
    fn element(&mut self, name: &str, function: bool) -> Option<After> {
        let compound = Within { no_elements: true, compound: true, ..Within::default() };
        if function {
            let (fits, after) = match name {
                "part" => (self.within(|p| p.names(false) > 0), After::Element),
                "slotted" => (self.within(|p| p.list(Within { single: true, ..compound })), After::Never),
                "cue" => (self.within(|p| p.list(compound)), After::Only("")),
                "highlight" => (self.within(|p| p.names(false) == 1), After::Only("")),
                "picker" => (self.within(|p| p.names(false) == 1), After::Element),
                "scroll-button" => (self.within(Self::scroll_button), After::ScrollButton),
                "view-transition-group" | "view-transition-image-pair" | "view-transition-old" | "view-transition-new" | "view-transition-group-children" => {
                    (self.within(Self::transition), After::Only("only-child"))
                }
                _ => return None,
            };
            return fits.then_some(after);
        }
        Some(match name {
            "before" | "after" | "first-line" | "first-letter" | "marker" | "placeholder" | "backdrop" | "view-transition" | "spelling-error" | "grammar-error"
            | "target-text" | "checkmark" | "picker-icon" | "interest-hint" => After::Only(""),
            "column" => After::Never,
            "selection" => After::Only("window-inactive"),
            "search-text" => After::Only("current"),
            "cue" | "file-selector-button" => After::UserAction,
            "details-content" | "permission-icon" => After::Element,
            "scroll-marker" => After::ScrollMarker,
            "scroll-marker-group" => After::ScrollMarkers,
            "-webkit-scrollbar" | "-webkit-scrollbar-button" | "-webkit-scrollbar-corner" | "-webkit-scrollbar-thumb" | "-webkit-scrollbar-track"
            | "-webkit-scrollbar-track-piece" | "-webkit-resizer" => After::ScrollBar,
            _ if name.starts_with("-webkit-") => After::UserAction,
            _ => return None,
        })
    }

    // ---- arguments ----

    /// Goes past the arguments of `:is()`, which leaves out what is no selector: nothing in them is wrong.
    fn forgiving(&mut self) -> bool {
        let mut open = vec![')'];
        while let Some(end) = open.last().copied() {
            match &self.next {
                Token::End => return true,
                Token::Function(_) | Token::Char('(') => open.push(')'),
                Token::Char('[') => open.push(']'),
                Token::Char('{') => open.push('}'),
                Token::Char(c) if *c == end => {
                    open.pop();
                }
                _ => {}
            }
            self.advance();
        }
        true
    }

    /// How many names there are up to the bracket's end, with a comma between them or none.
    fn names(&mut self, commas: bool) -> usize {
        let mut count = 0;
        loop {
            self.space();
            if commas && count > 0 {
                if !self.eat(',') {
                    return count;
                }
                self.space();
            }
            if self.ident().is_none() {
                return if commas && count > 0 { 0 } else { count };
            }
            count += 1;
        }
    }

    fn scroll_button(&mut self) -> bool {
        self.space();
        if self.eat('*') {
            return true;
        }
        let sides = ["up", "down", "left", "right", "block-start", "block-end", "inline-start", "inline-end"];
        self.ident().is_some_and(|name| sides.iter().any(|side| name.eq_ignore_ascii_case(side)))
    }

    /// `*`, `a`, `a.b`, `a .b` or `.a`.
    fn transition(&mut self) -> bool {
        self.space();
        let any = self.eat('*');
        let named = !any && matches!(self.next, Token::Ident(_));
        if named && !self.custom_ident() {
            return false;
        }
        if named {
            self.space();
        }
        let mut some = any || named;
        while self.eat('.') {
            if !self.custom_ident() {
                return false;
            }
            self.space();
            some = true;
        }
        some
    }

    /// A name that is none of CSS's own words.
    fn custom_ident(&mut self) -> bool {
        const WORDS: [&str; 6] = ["inherit", "initial", "unset", "revert", "revert-layer", "default"];
        self.ident().is_some_and(|name| !WORDS.iter().any(|word| name.eq_ignore_ascii_case(word)))
    }

    /// `An+B`, and `of` a list when the class takes one.
    fn nth(&mut self, of: Option<Within>) -> bool {
        self.space();
        if !self.an_b() {
            return false;
        }
        self.space();
        match &self.next {
            Token::End | Token::Char(')') => true,
            Token::Ident(name) if name == "of" => {
                self.advance();
                of.is_some_and(|within| self.list(within))
            }
            _ => false,
        }
    }

    /// `An+B` (CSS Syntax §6), by its tokens: `odd`, `3`, `-n + 2`. Spaces are around the second sign only.
    fn an_b(&mut self) -> bool {
        let plus = self.eat('+');
        let step = match &self.next {
            Token::Number(number, unit) if !plus && is_integer(number) => unit.to_ascii_lowercase(),
            Token::Ident(name) => {
                let name = name.to_ascii_lowercase();
                match name.strip_prefix('-') {
                    Some(rest) if !plus => rest.to_owned(),
                    _ if !plus && matches!(name.as_str(), "odd" | "even") => String::new(),
                    _ => name,
                }
            }
            _ => return false,
        };
        self.advance();
        if step.is_empty() {
            return true;
        }
        let Some(rest) = step.strip_prefix('n') else { return false };
        if let Some(offset) = rest.strip_prefix('-') {
            self.space();
            return if offset.is_empty() { self.digits() } else { is_digits(offset) };
        }
        self.space();
        match &self.next {
            Token::Number(number, unit) if number.starts_with(['+', '-']) => {
                let fits = unit.is_empty() && is_integer(number);
                self.advance();
                rest.is_empty() && fits
            }
            Token::Char('+' | '-') => {
                self.advance();
                self.space();
                rest.is_empty() && self.digits()
            }
            _ => rest.is_empty(),
        }
    }

    /// A number of digits only.
    fn digits(&mut self) -> bool {
        let fits = matches!(&self.next, Token::Number(number, unit) if is_digits(number) && unit.is_empty());
        self.advance();
        fits
    }

    // ---- tokens ----

    /// The next token. Every one but `End` goes past a character at least: `forgiving` reads until the end.
    fn token(&mut self) -> Token<'a> {
        while let Some(comment) = self.rest.strip_prefix("/*") {
            self.rest = comment.find("*/").map_or("", |end| &comment[end + 2..]);
        }
        let all = self.rest;
        let Some(first) = all.chars().next() else { return Token::End };
        if is_space(first) {
            self.rest = all.trim_start_matches(is_space);
            return Token::Space;
        }
        if starts_number(all) {
            let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
            let mut end = usize::from(matches!(first, '+' | '-'));
            end += digits(&all[end..]);
            if all[end..].starts_with('.') && digits(&all[end + 1..]) > 0 {
                end += 1 + digits(&all[end + 1..]);
            }
            let (number, rest) = all.split_at(end);
            self.rest = rest;
            let mut unit = Cow::Borrowed("");
            if starts_ident(rest) {
                unit = self.name();
            } else if let Some(after) = rest.strip_prefix('%') {
                self.rest = after;
                unit = Cow::Borrowed("%");
            }
            return Token::Number(number, unit);
        }
        if let Some(rest) = all.strip_prefix("-->").or_else(|| all.strip_prefix("<!--")) {
            self.rest = rest;
            return Token::Bad;
        }
        if starts_ident(all) {
            let name = self.name();
            let Some(rest) = self.rest.strip_prefix('(') else { return Token::Ident(name) };
            self.rest = rest;
            return Token::Function(name);
        }
        self.rest = &all[first.len_utf8()..];
        match first {
            '"' | '\'' => self.string(first),
            '#' if self.rest.chars().next().is_some_and(is_name) || is_escape(self.rest) => {
                let ident = starts_ident(self.rest);
                self.name();
                Token::Hash(ident)
            }
            _ => Token::Char(first),
        }
    }

    /// A name, with its escapes read.
    fn name(&mut self) -> Cow<'a, str> {
        let end = self.rest.find(|c| !is_name(c)).unwrap_or(self.rest.len());
        let (plain, rest) = self.rest.split_at(end);
        self.rest = rest;
        if !is_escape(rest) {
            return Cow::Borrowed(plain);
        }
        let mut name = plain.to_owned();
        while is_escape(self.rest) {
            name.push(self.escape());
            let end = self.rest.find(|c| !is_name(c)).unwrap_or(self.rest.len());
            name.push_str(&self.rest[..end]);
            self.rest = &self.rest[end..];
        }
        Cow::Owned(name)
    }

    fn escape(&mut self) -> char {
        let rest = &self.rest[1..];
        let digits = rest.bytes().take(6).take_while(u8::is_ascii_hexdigit).count();
        if digits == 0 {
            let c = rest.chars().next();
            self.rest = &rest[c.map_or(0, char::len_utf8)..];
            return c.unwrap_or('\u{fffd}');
        }
        self.rest = &rest[digits..];
        let space = if self.rest.starts_with("\r\n") { 2 } else { usize::from(self.rest.starts_with(is_space)) };
        self.rest = &self.rest[space..];
        u32::from_str_radix(&rest[..digits], 16).ok().filter(|&code| code != 0).and_then(char::from_u32).unwrap_or('\u{fffd}')
    }

    fn string(&mut self, quote: char) -> Token<'a> {
        let mut chars = self.rest.char_indices();
        while let Some((at, c)) = chars.next() {
            match c {
                '\\' => {
                    if let Some((at, '\r')) = chars.next() {
                        if self.rest[at..].starts_with("\r\n") {
                            chars.next();
                        }
                    }
                }
                '\n' | '\r' | '\u{c}' => {
                    self.rest = &self.rest[at..];
                    return Token::Bad;
                }
                _ if c == quote => {
                    self.rest = &self.rest[at + 1..];
                    return Token::Text;
                }
                _ => {}
            }
        }
        self.rest = "";
        Token::Text
    }
}

/// The white space of CSS: not a vertical tab or a no-break space, which are no space there.
pub fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}')
}

/// Whether a name goes on with `c`. A zero is read as U+FFFD.
fn is_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '\0') || !c.is_ascii()
}

/// A backslash escapes whatever is not the end of a line, and the end of the text.
fn is_escape(text: &str) -> bool {
    text.strip_prefix('\\').is_some_and(|rest| !rest.starts_with(['\n', '\r', '\u{c}']))
}

fn starts_ident(text: &str) -> bool {
    let start = |text: &str| is_escape(text) || text.chars().next().is_some_and(|c| is_name(c) && c != '-' && !c.is_ascii_digit());
    match text.strip_prefix('-') {
        Some(rest) => rest.starts_with('-') || start(rest),
        None => start(text),
    }
}

fn starts_number(text: &str) -> bool {
    let text = text.strip_prefix(['+', '-']).unwrap_or(text);
    text.strip_prefix('.').unwrap_or(text).starts_with(|c: char| c.is_ascii_digit())
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn is_integer(number: &str) -> bool {
    is_digits(number.strip_prefix(['+', '-']).unwrap_or(number))
}

/// How many tokens `text` has, for a test.
#[doc(hidden)]
pub fn tokens(text: &str) -> usize {
    let mut parser = Parser { rest: text, next: Token::End, depth: 0 };
    // One more than there can be is enough to see that they do not end.
    (0..=text.chars().count()).take_while(|_| parser.token() != Token::End).count()
}
