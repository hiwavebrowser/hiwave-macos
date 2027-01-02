//! What may go in a report: the program's own words, never what a page or a person supplied.
//!
//! Log lines and panic messages mix literals with values ("Navigating to {url}"). A formatted
//! literal reaches the writer as a pointer into the executable's read-only image; a value comes
//! from the heap or the stack. So a piece of text is kept only when it lies inside the image.

use std::any::Any;
use std::fmt;
use std::ops::Range;
use std::sync::OnceLock;

/// What stands for a value left out.
const HIDDEN: &str = "\u{2026}";

/// The executable's read-only text, as addresses. Empty where it is not known: then nothing
/// counts as a literal.
fn image() -> &'static [Range<usize>] {
    static IMAGE: OnceLock<Vec<Range<usize>>> = OnceLock::new();
    IMAGE.get_or_init(find_image)
}

/// Look the image up now, not inside a panic.
pub(crate) fn warm_up() {
    let _ = image();
}

#[cfg(target_os = "macos")]
fn find_image() -> Vec<Range<usize>> {
    extern "C" {
        fn getsegmentdata(header: *const libc::c_void, name: *const libc::c_char, size: *mut libc::c_ulong) -> *mut u8;
    }
    let header = crate::frames::executable_header();
    [c"__TEXT", c"__DATA_CONST"]
        .iter()
        .filter_map(|name| {
            let mut size: libc::c_ulong = 0;
            // SAFETY: the header is the running executable's; the call reads its load commands.
            let at = unsafe { getsegmentdata(header.cast(), name.as_ptr(), &mut size) } as usize;
            (at != 0).then(|| at..at + size as usize)
        })
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn find_image() -> Vec<Range<usize>> {
    Vec::new()
}

/// Whether `text` is a literal of the program that may be shown. Not a short run of letters (an
/// encoder's table spells a value two or three characters at a time), and nothing shaped like a
/// host name (a table of known sites says which one was visited).
fn is_own_words(text: &str) -> bool {
    let at = text.as_ptr() as usize;
    if !image().iter().any(|r| r.contains(&at) && at + text.len() <= r.end) {
        return false;
    }
    if text.len() <= 3 && text.bytes().any(|b| b.is_ascii_alphanumeric()) {
        return false;
    }
    let b = text.as_bytes();
    !b.windows(3).any(|w| w[1] == b'.' && w[0].is_ascii_alphanumeric() && w[2].is_ascii_alphanumeric())
}

/// A writer that keeps the program's own words and puts one mark where values were.
pub(crate) struct OwnWords<'a, W: fmt::Write> {
    out: &'a mut W,
    hidden: bool,
}

impl<'a, W: fmt::Write> OwnWords<'a, W> {
    pub(crate) fn new(out: &'a mut W) -> Self {
        OwnWords { out, hidden: false }
    }
}

impl<W: fmt::Write> fmt::Write for OwnWords<'_, W> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if s.is_empty() {
            return Ok(());
        }
        if is_own_words(s) {
            self.hidden = false;
            return self.out.write_str(s);
        }
        if self.hidden {
            return Ok(());
        }
        self.hidden = true;
        self.out.write_str(HIDDEN)
    }
}

/// Messages the standard library builds out of numbers only; `#` is a number.
const NUMERIC: &[&str] = &[
    "index out of bounds: the len is # but the index is #",
    "range end index # out of range for slice of length #",
    "range start index # out of range for slice of length #",
    "slice index starts at # but ends at #",
    "copy_from_slice: source slice length (#) does not match destination slice length (#)",
    "source slice length (#) does not match destination slice length (#)",
];

/// Messages whose start is the standard library's and whose rest may quote a value.
const PREFIXES: &[&str] = &[
    "called `Result::unwrap()` on an `Err` value",
    "assertion `left == right` failed",
    "assertion `left != right` failed",
    "byte index",
    "start byte index",
    "end byte index",
    "already borrowed",
    "already mutably borrowed",
    "internal error: entered unreachable code",
    "not implemented",
    "not yet implemented",
];

fn matches_numeric(message: &str, template: &str) -> bool {
    let mut rest = message;
    let mut parts = template.split('#');
    let Some(first) = parts.next() else { return false };
    let Some(r) = rest.strip_prefix(first) else { return false };
    rest = r;
    for part in parts {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return false;
        }
        let Some(r) = rest[digits..].strip_prefix(part) else { return false };
        rest = r;
    }
    rest.is_empty()
}

/// The panic's message, as far as it is known to hold no value from a page.
pub(crate) fn panic_message(payload: &(dyn Any + Send), full: bool) -> String {
    let (message, literal) = match (payload.downcast_ref::<&'static str>(), payload.downcast_ref::<String>()) {
        (Some(s), _) => (*s, is_own_words(s)),
        (None, Some(s)) => (s.as_str(), false),
        (None, None) => return "(not text)".into(),
    };
    if full || literal || NUMERIC.iter().any(|t| matches_numeric(message, t)) {
        return message.to_string();
    }
    match PREFIXES.iter().find(|p| message.starts_with(**p)) {
        Some(prefix) => format!("{prefix} {HIDDEN} (the rest may quote a page, so it is left out)"),
        None => format!("(left out: it may quote a page; {} bytes)", message.len()),
    }
}

/// A source path without the builder's home directory.
pub(crate) fn source_path(path: &str) -> String {
    for marker in ["/registry/src/", "/git/checkouts/", "/rustc/"] {
        if let Some((_, rest)) = path.split_once(marker) {
            return rest.split_once('/').map_or(rest, |(_, file)| file).to_string();
        }
    }
    match path.find("crates/").or_else(|| path.find("third_party/")) {
        Some(at) => path[at..].to_string(),
        None if path.starts_with('/') => path.rsplit('/').next().unwrap_or_default().to_string(),
        None => path.to_string(),
    }
}

/// Thread names are the program's; anything else in one is left out.
pub(crate) fn thread_name(name: &str) -> &str {
    let plain = name.len() <= 40 && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'));
    if plain { name } else { "(name left out)" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write;

    fn shown(args: fmt::Arguments<'_>) -> String {
        let mut out = String::new();
        OwnWords::new(&mut out).write_fmt(args).unwrap();
        out
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn literals_stay_and_values_go() {
        let url = String::from("https://bank.example/secret?q=1");
        let title = String::from("My \"secret\" page");
        assert_eq!(shown(format_args!("Navigating content to: {url}")), "Navigating content to: \u{2026}");
        let debug = shown(format_args!("Title is {:?} now", Some(&title)));
        assert!(!debug.contains("secret") && debug.starts_with("Title is Some"), "{debug}");
        assert_eq!(shown(format_args!("took {} of it", std::hint::black_box(1234))), "took \u{2026} of it");
        for c in ["\u{202e}", "x"] {
            assert!(!shown(format_args!("char {:?} here", c.to_string())).contains(c));
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_static_table_does_not_spell_out_a_value() {
        // Percent-encoding and per-site tables hand out literals too.
        const HEX: [&str; 3] = ["%41", "%42", "%43"];
        let site: &'static str = "bank.example.com";
        assert_eq!(shown(format_args!("{}{}{}", HEX[0], HEX[1], HEX[2])), "\u{2026}");
        assert!(!shown(format_args!("compat entry for {}", std::hint::black_box(site))).contains("bank"));
    }

    #[test]
    fn panic_messages() {
        let boxed = |s: &str| Box::new(s.to_string()) as Box<dyn Any + Send>;
        assert_eq!(
            panic_message(&*boxed("index out of bounds: the len is 3 but the index is 7"), false),
            "index out of bounds: the len is 3 but the index is 7"
        );
        for secret in [
            "byte index 4 is not a char boundary; it is inside 'é' (bytes 3..5) of `secret page`",
            "called `Result::unwrap()` on an `Err` value: \"secret page\"",
            "index out of bounds: the len is 3 but the index is 7 secret",
            "secret page",
        ] {
            let shown = panic_message(&*boxed(secret), false);
            assert!(!shown.contains("secret"), "{shown}");
            assert_eq!(panic_message(&*boxed(secret), true), secret);
        }
    }

    #[test]
    fn paths_lose_the_home_directory() {
        assert_eq!(source_path("/Users/someone/.cargo/registry/src/index.crates.io-1949/png-0.17/src/a.rs"), "png-0.17/src/a.rs");
        assert_eq!(source_path("/Users/someone/w/crates/rustkit-css/src/lib.rs"), "crates/rustkit-css/src/lib.rs");
        assert_eq!(source_path("/rustc/abc123/library/core/src/option.rs"), "library/core/src/option.rs");
        assert_eq!(source_path("/Users/someone/x.rs"), "x.rs");
    }
}
