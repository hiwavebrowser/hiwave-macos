//! White space that a value may leave out (CSS Syntax 3 §9): a token that ends a function, a block or a string needs none
//! after it, and minifiers take it away: `minmax(0,1fr)auto`, `"a b"10px`, `[a]10px[b]`. The readers of the single
//! properties part a value at its spaces, so it is given them first.

use std::borrow::Cow;

/// `value` with a space between two tokens where one of them ends with `)`, `]` or a quote or begins with `[` or a quote.
/// Strings and `url()` are copied as they are.
pub fn spaced(value: &str) -> Cow<'_, str> {
    let bytes = value.as_bytes();
    // Nearly every value: one look at each pair of bytes.
    if !bytes.windows(2).any(|pair| ends(pair[0]) && !joins(pair[1]) || begins(pair)) {
        return Cow::Borrowed(value);
    }
    let mut out = String::new();
    // What of `value` is in `out`, and where the token before `at` has ended by itself.
    let (mut copied, mut at, mut ended) = (0, 0, false);
    while at < bytes.len() {
        let b = bytes[at];
        if (ended && !joins(b)) || (at > 0 && begins(&bytes[at - 1..])) {
            out.push_str(&value[copied..at]);
            out.push(' ');
            copied = at;
        }
        ended = false;
        at += 1;
        match b {
            b'\\' => at += 1,
            b')' | b']' => ended = true,
            b'"' | b'\'' => {
                at = string_end(bytes, at, b);
                ended = true;
            }
            b'(' if is_url(&bytes[..at - 1]) => {
                let inside = at + bytes[at..].iter().take_while(|b| b.is_ascii_whitespace()).count();
                if !matches!(bytes.get(inside), Some(b'"' | b'\'')) {
                    while at < bytes.len() && bytes[at] != b')' {
                        at += 1 + usize::from(bytes[at] == b'\\');
                    }
                    at = (at + 1).min(bytes.len());
                    ended = true;
                }
            }
            _ => {}
        }
    }
    if out.is_empty() {
        return Cow::Borrowed(value);
    }
    out.push_str(&value[copied..]);
    Cow::Owned(out)
}

/// Whether a token ends with `b`, whatever comes after it.
fn ends(b: u8) -> bool {
    matches!(b, b')' | b']' | b'"' | b'\'')
}

/// Whether nothing is to be put before `b`.
fn joins(b: u8) -> bool {
    b.is_ascii_whitespace() || matches!(b, b')' | b']' | b',' | b'/' | b'*' | b';' | b'!' | b'(' | b'}' | b':')
}

/// Whether the second byte of `pair` begins a block or a string right behind another token.
fn begins(pair: &[u8]) -> bool {
    matches!(pair[1], b'[' | b'"' | b'\'')
        && !pair[0].is_ascii_whitespace()
        && !matches!(pair[0], b'(' | b'[' | b',' | b'/' | b'=' | b'\\')
}

/// The place behind the string that begins with `quote` before `at`.
fn string_end(bytes: &[u8], mut at: usize, quote: u8) -> usize {
    while at < bytes.len() && bytes[at] != quote {
        at += 1 + usize::from(bytes[at] == b'\\');
    }
    (at + 1).min(bytes.len())
}

fn is_url(before: &[u8]) -> bool {
    before.len() >= 3 && before[before.len() - 3..].eq_ignore_ascii_case(b"url")
}

#[cfg(test)]
mod tests {
    use super::spaced;

    #[test]
    fn tokens_that_need_no_space_between_them_get_one() {
        for (value, want) in [
            ("minmax(0,1fr)auto", "minmax(0,1fr) auto"),
            ("calc((1px + 2px)*2)-4px", "calc((1px + 2px)*2) -4px"),
            ("[a]10px[b]20px", "[a] 10px [b] 20px"),
            ("\"a b\"10px\"c d\"20px/1fr", "\"a b\" 10px \"c d\" 20px/1fr"),
            ("linear-gradient(red,blue)0 0/10px", "linear-gradient(red,blue) 0 0/10px"),
            ("url(a)no-repeat", "url(a) no-repeat"),
            ("url(data:image/svg+xml;a='b'[c]\\)d)#fff", "url(data:image/svg+xml;a='b'[c]\\)d) #fff"),
            ("url( 'a)b' )x", "url( 'a)b' ) x"),
            ("rgba(0,0,0,.5).5px", "rgba(0,0,0,.5) .5px"),
            ("translate(1px)rotate(2deg)", "translate(1px) rotate(2deg)"),
            ("\"é\"\"ü\"", "\"é\" \"ü\""),
        ] {
            assert_eq!(spaced(value), want);
        }
    }

    #[test]
    fn a_value_that_has_them_is_as_it_was() {
        for value in [
            "", "red", "calc(1px + 2px) 3px", "rgb(0 0 0/.5)", "\"a\", 'b)c'", "url(a(b)", "url(\"a\")", "max(1px,min(2px,3px))*2",
            "minmax(0,1fr)/auto", "a\\)b", "a\\\"b", "(", ")", "\"open", "url(", "[a] 1fr [b]", "repeat(2,[a] 1fr)", "attr(x)!x",
        ] {
            assert!(matches!(spaced(value), std::borrow::Cow::Borrowed(v) if v == value), "{value}: {}", spaced(value));
        }
    }
}
