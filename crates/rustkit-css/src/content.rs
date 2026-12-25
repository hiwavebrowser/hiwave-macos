//! The text a `content` value generates (CSS Content 3 §2, CSS Syntax §4.3.5
//! and §4.3.7).
//!
//! Icon fonts name their glyph by escape: `content: "\f007"`. The value used
//! to be taken as the text between its first and last quote, so the escape
//! was shown as written, five characters of the fallback font where one icon
//! goes, and `"x" "y"` came out as `x" "y`.

/// The string for a `content` value: its quoted strings, escapes resolved,
/// joined in order. `None` when the value holds no string.
///
/// Components that are not strings (`attr()`, `url()`) generate nothing here; that is a limit, not
/// the standard. A value with a counter or a quote has pieces (`content_pieces`).
/// Whatever follows a top-level `/` is alternative text for assistive
/// technology and is not rendered.
pub fn content_string(value: &str) -> Option<String> {
    let mut out: Option<String> = None;
    let mut chars = value.chars().peekable();
    let mut depth = 0usize;
    while let Some(c) = chars.next() {
        match c {
            '"' | '\'' => {
                let text = string_token(&mut chars, c);
                if depth == 0 {
                    out.get_or_insert_with(String::new).push_str(&text);
                }
            }
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            '/' if depth == 0 => break,
            _ => {}
        }
    }
    out
}

/// `quotes` (CSS Content 3 §2.4.1); inherited.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Quotes {
    /// English marks. By the element's language is a limit, not drawn.
    #[default]
    Auto,
    None,
    /// Opening and closing marks, by depth.
    Pairs(std::sync::Arc<[(String, String)]>),
}

impl Quotes {
    /// `None` when invalid.
    pub fn parse(value: &str) -> Option<Self> {
        let v = value.trim();
        if v.eq_ignore_ascii_case("auto") {
            return Some(Self::Auto);
        }
        if v.eq_ignore_ascii_case("none") {
            return Some(Self::None);
        }
        let mut strings = Vec::new();
        let mut chars = v.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '"' | '\'' => strings.push(string_token(&mut chars, c)),
                c if c.is_whitespace() => {}
                _ => return None,
            }
        }
        if strings.is_empty() || strings.len() % 2 != 0 {
            return None;
        }
        let mut strings = strings.into_iter();
        let mut pairs = Vec::new();
        while let (Some(open), Some(close)) = (strings.next(), strings.next()) {
            pairs.push((open, close));
        }
        Some(Self::Pairs(pairs.into()))
    }

    /// The marks at `depth`; the last pair serves every deeper one.
    pub fn pair(&self, depth: usize) -> (&str, &str) {
        match self {
            Self::Auto if depth == 0 => ("\u{201c}", "\u{201d}"),
            Self::Auto => ("\u{2018}", "\u{2019}"),
            Self::None => ("", ""),
            Self::Pairs(pairs) => {
                pairs.get(depth).or(pairs.last()).map_or(("", ""), |(open, close)| (open.as_str(), close.as_str()))
            }
        }
    }
}

/// One piece of a `content` value that holds a counter or a quote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Text(std::sync::Arc<str>),
    /// `counter(name, style)`, or `counters(name, separator, style)` when it has a separator.
    Counter { name: std::sync::Arc<str>, separator: Option<std::sync::Arc<str>>, style: std::sync::Arc<str> },
    /// `open-quote`, or `no-open-quote`, which is not shown.
    OpenQuote { shown: bool },
    CloseQuote { shown: bool },
}

fn quote_piece(word: &str) -> Option<Piece> {
    Some(match word.to_ascii_lowercase().as_str() {
        "open-quote" => Piece::OpenQuote { shown: true },
        "no-open-quote" => Piece::OpenQuote { shown: false },
        "close-quote" => Piece::CloseQuote { shown: true },
        "no-close-quote" => Piece::CloseQuote { shown: false },
        _ => return None,
    })
}

/// Whether `value` calls `counter()` or `counters()` outside a string.
pub fn names_counter(value: &str) -> bool {
    let mut chars = value.chars().peekable();
    let mut word = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' | '\'' => {
                string_token(&mut chars, c);
                word.clear();
            }
            '(' if word.eq_ignore_ascii_case("counter") || word.eq_ignore_ascii_case("counters") => return true,
            c if c.is_ascii_alphanumeric() || c == '-' => word.push(c),
            _ => word.clear(),
        }
    }
    false
}

/// The pieces of a `content` value that names a counter or a quote, in order; `None` for any other
/// value and for one whose counter does not parse.
pub fn content_pieces(value: &str) -> Option<Vec<Piece>> {
    let mut out = Vec::new();
    let mut found = false;
    let mut chars = value.chars().peekable();
    let mut word = String::new();
    while let Some(c) = chars.next() {
        if !(c.is_ascii_alphanumeric() || c == '-' || c == '(') {
            if let Some(quote) = quote_piece(&word) {
                out.push(quote);
                found = true;
            }
            word.clear();
        }
        match c {
            '"' | '\'' => out.push(Piece::Text(string_token(&mut chars, c).into())),
            '(' => {
                // The arguments, to the matching parenthesis; one in a string does not count.
                let (mut args, mut depth) = (String::new(), 0usize);
                loop {
                    let a = chars.next()?;
                    match a {
                        '(' => depth += 1,
                        ')' if depth == 0 => break,
                        ')' => depth -= 1,
                        _ => {}
                    }
                    args.push(a);
                    if a == '"' || a == '\'' {
                        loop {
                            let s = chars.next()?;
                            args.push(s);
                            if s == '\\' {
                                args.extend(chars.next());
                            } else if s == a {
                                break;
                            }
                        }
                    }
                }
                if word.eq_ignore_ascii_case("counter") || word.eq_ignore_ascii_case("counters") {
                    out.push(crate::lists::counter_piece(&word, &args)?);
                    found = true;
                }
            }
            '/' => break,
            c if c.is_ascii_alphanumeric() || c == '-' => {
                word.push(c);
                continue;
            }
            _ => {}
        }
        word.clear();
    }
    if let Some(quote) = quote_piece(&word) {
        out.push(quote);
        found = true;
    }
    found.then_some(out)
}

/// Consume a string token whose opening quote has been read, up to its
/// closing quote, an unescaped newline or the end of the input.
pub(crate) fn string_token(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, quote: char) -> String {
    let mut text = String::new();
    while let Some(c) = chars.next() {
        if c == quote || c == '\n' {
            break;
        }
        if c != '\\' {
            text.push(c);
            continue;
        }
        match chars.peek().copied() {
            // A backslash at the end of the input stands for nothing.
            None => {}
            // An escaped newline continues the string on the next line.
            Some('\n') => {
                chars.next();
            }
            Some(h) if h.is_ascii_hexdigit() => {
                let mut code = 0u32;
                let mut digits = 0;
                while let Some(d) = chars.peek().and_then(|d| d.to_digit(16)) {
                    if digits == 6 {
                        break;
                    }
                    code = code * 16 + d;
                    digits += 1;
                    chars.next();
                }
                // One white space after a hex escape belongs to the escape.
                if matches!(chars.peek(), Some(' ' | '\t' | '\n')) {
                    chars.next();
                }
                text.push(match char::from_u32(code) {
                    Some(ch) if code != 0 => ch,
                    _ => char::REPLACEMENT_CHARACTER,
                });
            }
            Some(other) => {
                chars.next();
                text.push(other);
            }
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{content_pieces, content_string, Piece, Quotes};

    #[test]
    fn hex_escapes() {
        assert_eq!(content_string(r#""\E721""#).as_deref(), Some("\u{E721}"));
        assert_eq!(content_string(r#""\41 B""#).as_deref(), Some("AB"));
        assert_eq!(content_string(r#""\41  B""#).as_deref(), Some("A B"));
        assert_eq!(content_string(r#""\000041B""#).as_deref(), Some("AB"));
        assert_eq!(content_string(r#""\41\42""#).as_deref(), Some("AB"));
        assert_eq!(content_string(r#""\1F600""#).as_deref(), Some("\u{1F600}"));
    }

    #[test]
    fn a_code_point_that_is_not_a_character_is_the_replacement_character() {
        assert_eq!(content_string(r#""\0""#).as_deref(), Some("\u{FFFD}"));
        assert_eq!(content_string(r#""\110000""#).as_deref(), Some("\u{FFFD}"));
        assert_eq!(content_string(r#""\D800""#).as_deref(), Some("\u{FFFD}"));
    }

    #[test]
    fn escaped_characters_and_line_continuation() {
        assert_eq!(content_string(r#""a\"b""#).as_deref(), Some("a\"b"));
        assert_eq!(content_string(r#""\\""#).as_deref(), Some("\\"));
        assert_eq!(content_string(r"'it\'s'").as_deref(), Some("it's"));
        assert_eq!(content_string(r#""\g""#).as_deref(), Some("g"));
        assert_eq!(content_string("\"a\\\nb\"").as_deref(), Some("ab"));
        assert_eq!(content_string("\"a\\").as_deref(), Some("a"));
    }

    #[test]
    fn several_components() {
        assert_eq!(content_string(r#""x" "y""#).as_deref(), Some("xy"));
        assert_eq!(
            content_string(r#""\2192" / "arrow""#).as_deref(),
            Some("\u{2192}")
        );
        assert_eq!(content_string(r#""a/b""#).as_deref(), Some("a/b"));
        assert_eq!(
            content_string(r#""a" attr(data-x) "b""#).as_deref(),
            Some("ab")
        );
        assert_eq!(
            content_string(r#"url("a/b.png") "x""#).as_deref(),
            Some("x")
        );
        assert_eq!(content_string(r#""""#).as_deref(), Some(""));
        assert_eq!(content_string("''").as_deref(), Some(""));
    }

    #[test]
    fn no_string_is_no_content() {
        assert_eq!(content_string("attr(data-x)"), None);
        assert_eq!(content_string("counter(item)"), None);
        assert_eq!(content_string(r#"url("a.png")"#), None);
        assert_eq!(content_string("open-quote"), None);
    }

    #[test]
    fn quotes_parse_and_pair_by_depth() {
        assert_eq!(Quotes::parse(" AUTO "), Some(Quotes::Auto));
        assert_eq!(Quotes::parse("none"), Some(Quotes::None));
        for invalid in ["", "'a'", "'a' 'b' 'c'", "a b", "'a' b"] {
            assert_eq!(Quotes::parse(invalid), None, "{invalid}");
        }
        let two = Quotes::parse(r#""\2018" '\2019' "<" ">""#).unwrap();
        assert_eq!((two.pair(0), two.pair(1), two.pair(5)), (("\u{2018}", "\u{2019}"), ("<", ">"), ("<", ">")));
    }

    #[test]
    fn a_content_with_quotes_has_pieces() {
        let (open, close) = (Piece::OpenQuote { shown: true }, Piece::CloseQuote { shown: true });
        assert_eq!(content_pieces("open-quote"), Some(vec![open.clone()]));
        assert_eq!(
            content_pieces("open-quote'x'NO-close-quote close-quote / 'alt'"),
            Some(vec![open, Piece::Text("x".into()), Piece::CloseQuote { shown: false }, close])
        );
        assert_eq!(content_pieces("'open-quote'"), None);
    }
}
