//! css-lists-3: list markers, counters, and the text a counter makes.

use crate::content::{string_token, Piece};
use std::sync::Arc;

/// `list-style-type`. A counter style this does not draw (`hebrew`, an `@counter-style`) keeps its
/// name and counts in decimal, the fallback of css-counter-styles-3 §2.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ListStyleType {
    /// A counter style by its lowercase name (author names keep their case).
    Named(Arc<str>),
    /// `list-style-type: "- "`: the marker as written.
    Text(Arc<str>),
    None,
    /// The initial value.
    #[default]
    Disc,
}

/// A marker drawn as a shape, not as text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerSymbol {
    Disc,
    Circle,
    Square,
    DisclosureOpen,
    DisclosureClosed,
}

impl ListStyleType {
    pub fn parse(value: &str) -> Option<Self> {
        let v = value.trim();
        let mut chars = v.chars().peekable();
        if let Some(q @ ('"' | '\'')) = chars.next() {
            let text = string_token(&mut chars, q);
            return chars.next().is_none().then(|| Self::Text(text.into()));
        }
        if !is_ident(v) {
            return None;
        }
        Some(match v.to_ascii_lowercase().as_str() {
            "none" => Self::None,
            "disc" => Self::Disc,
            lower if is_known(lower) => Self::Named(lower.into()),
            _ => Self::Named(v.into()),
        })
    }

    /// As `getComputedStyle` reads it.
    pub fn css_text(&self) -> String {
        match self {
            Self::Named(name) => name.to_string(),
            Self::Text(text) => format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")),
            Self::None => "none".into(),
            Self::Disc => "disc".into(),
        }
    }

    pub fn symbol(&self) -> Option<MarkerSymbol> {
        match self {
            Self::Disc => Some(MarkerSymbol::Disc),
            Self::Named(name) => symbol(name),
            _ => None,
        }
    }

    /// The marker's text for list item number `n`; `None` for a shape or no marker.
    pub fn marker_text(&self, n: i32) -> Option<String> {
        match self {
            Self::Text(text) => Some(text.to_string()),
            Self::Named(name) if symbol(name).is_none() => Some(format!("{}. ", counter_text(n, name))),
            _ => None,
        }
    }
}

fn symbol(name: &str) -> Option<MarkerSymbol> {
    Some(match name {
        "disc" => MarkerSymbol::Disc,
        "circle" => MarkerSymbol::Circle,
        "square" => MarkerSymbol::Square,
        "disclosure-open" => MarkerSymbol::DisclosureOpen,
        "disclosure-closed" => MarkerSymbol::DisclosureClosed,
        _ => return None,
    })
}

fn is_known(lower: &str) -> bool {
    symbol(lower).is_some()
        || matches!(
            lower,
            "decimal" | "decimal-leading-zero" | "lower-alpha" | "lower-latin" | "upper-alpha" | "upper-latin"
                | "lower-roman" | "upper-roman" | "lower-greek"
        )
}

fn is_ident(v: &str) -> bool {
    let body = v.strip_prefix('-').unwrap_or(v);
    body.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || c == '-' || !c.is_ascii())
        && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || !c.is_ascii())
}

/// `n` in counter style `style`. Out of the style's range, and in a style not known here, it is
/// decimal.
pub fn counter_text(n: i32, style: &str) -> String {
    let letters = |from: u32, count: i64| -> Option<String> {
        let mut n = i64::from(n);
        if n < 1 {
            return None;
        }
        let mut out = Vec::new();
        while n > 0 {
            n -= 1;
            out.push(char::from_u32(from + (n % count) as u32)?);
            n /= count;
        }
        Some(out.iter().rev().collect())
    };
    let drawn = match style {
        "lower-alpha" | "lower-latin" => letters('a' as u32, 26),
        "upper-alpha" | "upper-latin" => letters('A' as u32, 26),
        "lower-greek" => letters(0, 24).map(|s| {
            // α to ω without the final sigma.
            s.chars().filter_map(|c| char::from_u32(0x3b1 + c as u32 + u32::from(c as u32 >= 17))).collect()
        }),
        "lower-roman" => roman(n),
        "upper-roman" => roman(n).map(|s| s.to_uppercase()),
        "decimal-leading-zero" => {
            let sign = if n < 0 { "-" } else { "" };
            Some(format!("{sign}{:02}", n.unsigned_abs()))
        }
        "none" => Some(String::new()),
        "disc" => Some("\u{2022}".into()),
        "circle" => Some("\u{25e6}".into()),
        "square" => Some("\u{25aa}".into()),
        "disclosure-open" => Some("\u{25be}".into()),
        "disclosure-closed" => Some("\u{25b8}".into()),
        _ => None,
    };
    drawn.unwrap_or_else(|| n.to_string())
}

fn roman(n: i32) -> Option<String> {
    if !(1..=3999).contains(&n) {
        return None;
    }
    let mut n = n;
    let mut out = String::new();
    for (value, text) in [
        (1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"),
        (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i"),
    ] {
        while n >= value {
            out.push_str(text);
            n -= value;
        }
    }
    Some(out)
}

/// What an element's markup says about lists that no CSS property holds. Not inherited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ListHints {
    /// `ul`, `ol`, `menu` or `dir`: its items count from its own start.
    pub is_list: bool,
    /// `<ol start>`.
    pub start: Option<i32>,
    /// `<ol reversed>`.
    pub reversed: bool,
    /// `<li value>`.
    pub value: Option<i32>,
    /// On a `<details>`: whether it is open.
    pub details_open: Option<bool>,
}

/// `counter-reset`, `counter-increment` or `counter-set`: each counter named and its integer.
pub type CounterList = Arc<[(Arc<str>, i32)]>;

/// A counter property's value; `default` is the integer a name without one takes. `Some(None)` is
/// `none`, `None` an invalid value.
pub fn parse_counters(value: &str, default: i32) -> Option<Option<CounterList>> {
    if value.trim().eq_ignore_ascii_case("none") {
        return Some(None);
    }
    let mut out: Vec<(Arc<str>, i32)> = Vec::new();
    let mut takes_integer = false;
    for token in value.split_whitespace() {
        if let (true, Ok(n)) = (takes_integer, token.parse::<i32>()) {
            out.last_mut()?.1 = n;
            takes_integer = false;
        } else if is_ident(token)
            && !["none", "inherit", "initial", "unset", "revert", "default"].iter().any(|k| token.eq_ignore_ascii_case(k))
        {
            out.push((token.into(), default));
            takes_integer = true;
        } else {
            return None;
        }
    }
    (!out.is_empty()).then(|| Some(out.into()))
}

/// `args` at its commas outside strings.
fn split_args(args: &str) -> Vec<&str> {
    let (mut out, mut from, mut quote, mut escaped) = (Vec::new(), 0, None, false);
    for (i, c) in args.char_indices() {
        match (quote, c) {
            _ if escaped => escaped = false,
            (_, '\\') => escaped = true,
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, ',') => {
                out.push(&args[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&args[from..]);
    out
}

/// The arguments of `counter()` / `counters()` as a content piece.
pub(crate) fn counter_piece(name: &str, args: &str) -> Option<Piece> {
    let args = split_args(args);
    let mut args = args.iter().map(|a| a.trim());
    let counter = args.next().filter(|n| is_ident(n))?;
    let separator = if name.eq_ignore_ascii_case("counters") {
        let quoted = args.next()?;
        let mut chars = quoted.chars().peekable();
        let quote = chars.next().filter(|c| matches!(c, '"' | '\''))?;
        Some(string_token(&mut chars, quote).into())
    } else {
        None
    };
    let style = match args.next() {
        None => "decimal".into(),
        Some(s) if is_ident(s) => {
            let lower = s.to_ascii_lowercase();
            if is_known(&lower) || lower == "none" { lower } else { s.to_string() }
        }
        Some(_) => return None,
    };
    args.next().is_none().then(|| Piece::Counter { name: counter.into(), separator, style: style.into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Chrome 148's marker text (tools/parity_oracle/css_lists_cases.json).
    #[test]
    fn numbers_in_each_style() {
        for (n, style, want) in [
            (1, "lower-alpha", "a"), (26, "lower-alpha", "z"), (27, "lower-latin", "aa"), (0, "lower-alpha", "0"),
            (703, "upper-alpha", "AAA"), (1994, "upper-roman", "MCMXCIV"), (4, "lower-roman", "iv"),
            (4000, "lower-roman", "4000"), (-3, "lower-roman", "-3"), (7, "decimal-leading-zero", "07"),
            (-7, "decimal-leading-zero", "-07"), (1, "lower-greek", "α"), (18, "lower-greek", "σ"),
            (24, "lower-greek", "ω"), (25, "lower-greek", "αα"), (5, "my-style", "5"),
        ] {
            assert_eq!(counter_text(n, style), want, "{n} {style}");
        }
    }

    #[test]
    fn counter_lists() {
        let read = |v, d| parse_counters(v, d).map(|l| l.map(|l| l.iter().map(|(n, i)| format!("{n}={i}")).collect::<Vec<_>>().join(" ")));
        assert_eq!(read("none", 0), Some(None));
        assert_eq!(read("a", 1), Some(Some("a=1".into())));
        assert_eq!(read("a 3 b c -2", 0), Some(Some("a=3 b=0 c=-2".into())));
        for bad in ["", "3", "a 3 4", "a 1.5", "a none", "a, b"] {
            assert_eq!(read(bad, 0), None, "{bad:?}");
        }
    }

    #[test]
    fn marker_types() {
        assert_eq!(ListStyleType::parse("LOWER-Alpha"), Some(ListStyleType::Named("lower-alpha".into())));
        assert_eq!(ListStyleType::parse("\"- \"").unwrap().marker_text(3).as_deref(), Some("- "));
        assert_eq!(ListStyleType::parse("decimal").unwrap().marker_text(3).as_deref(), Some("3. "));
        assert_eq!(ListStyleType::parse("square").unwrap().marker_text(3), None);
        assert_eq!(ListStyleType::parse("a b"), None);
        assert_eq!(ListStyleType::parse("3px"), None);
    }
}
