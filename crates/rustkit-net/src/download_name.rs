//! What a downloaded file is called, and whether a response is a file at all.
//!
//! The name comes from the page (`download`), the server (`Content-Disposition`) or the URL, and none of
//! them is trusted: the result is one name in the download directory, with no path in it, not hidden, and
//! with no character that is invisible or reorders the text around it. The rules are Chrome for Testing
//! 148's, measured (`tools/parity_oracle/anchor_download_cases.json`).

use std::fs::OpenOptions;
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

use url::Url;

/// The most bytes of a name (Chrome 148's 244): the disk's 255, less the partial file's suffix.
const MAX_NAME: usize = 255 - crate::download::PARTIAL_SUFFIX.len();

/// What a name is made from.
pub struct NameHints<'a> {
    pub url: &'a Url,
    /// The response's `Content-Disposition`.
    pub disposition: Option<&'a [u8]>,
    /// The link's `download` attribute.
    pub attribute: Option<&'a str>,
    pub content_type: Option<&'a str>,
}

/// A `Content-Disposition` header, read.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Disposition {
    /// The body is a file to save, not a page to show.
    pub attachment: bool,
    pub name: Option<String>,
}

impl Disposition {
    pub fn parse(value: &[u8]) -> Self {
        let mut parts = split_parameters(value).into_iter();
        let mut read = Self::default();
        let mut parameters = Vec::new();
        if let Some(kind) = parts.next() {
            let kind = trim(kind);
            // No type at all (`filename=x`): shown.
            if kind.contains(&b'=') {
                parameters.push(kind);
            } else {
                read.attachment = !kind.is_empty() && !kind.eq_ignore_ascii_case(b"inline");
            }
        }
        parameters.extend(parts);
        let (mut plain, mut extended) = (None, None);
        for parameter in parameters {
            let Some(at) = parameter.iter().position(|b| *b == b'=') else { continue };
            let (name, value) = (trim(&parameter[..at]), trim(&parameter[at + 1..]));
            if name.eq_ignore_ascii_case(b"filename") && plain.is_none() {
                plain = Some(text(&percent_decode(&unquote(value))));
            } else if name.eq_ignore_ascii_case(b"filename*") && extended.is_none() {
                extended = extended_value(value);
            }
        }
        read.name = extended.or(plain).filter(|name| !name.is_empty());
        read
    }
}

/// Whether a top-level navigation's response is saved instead of shown: an attachment, or a type HiWave
/// has no page for. (Chrome shows a PDF and media in a page of its own; HiWave has none, so it saves them.)
pub fn is_download(disposition: Option<&[u8]>, content_type: Option<&str>) -> bool {
    if disposition.is_some_and(|value| Disposition::parse(value).attachment) {
        return true;
    }
    let Some(essence) = content_type.map(essence).filter(|e| !e.is_empty()) else {
        return false;
    };
    let Some((top, sub)) = essence.split_once('/') else { return false };
    match top {
        "text" => matches!(sub, "csv" | "calendar" | "vcard" | "x-vcard"),
        "image" | "multipart" => false,
        "application" => {
            !(sub.ends_with("+xml")
                || sub.ends_with("+json")
                || matches!(sub, "xml" | "json" | "javascript" | "ecmascript" | "x-javascript" | "x-ecmascript"))
        }
        _ => true,
    }
}

fn essence(content_type: &str) -> String {
    content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase()
}

/// The name a file is saved under.
pub fn file_name(hints: &NameHints) -> String {
    // A name that was given and has nothing usable in it (`..`) is `download`, not the next source's.
    let asked = |name: Option<String>| {
        name.filter(|n| !n.is_empty()).map(|n| Some(safe(&n)).filter(|n| !n.is_empty()).unwrap_or_else(|| "download".into()))
    };
    let header = asked(hints.disposition.and_then(|value| Disposition::parse(value).name));
    let from_server = header.is_some();
    let name = header
        .or_else(|| asked(hints.attribute.map(str::to_string)))
        .or_else(|| asked(from_url(hints.url)))
        .unwrap_or_else(|| "download".to_string());
    let name = if from_server { name } else { with_extension(name, hints.content_type) };
    shortened(&name)
}

fn from_url(url: &Url) -> Option<String> {
    // A `data:` URL's path is its content.
    if !matches!(url.scheme(), "http" | "https" | "blob") {
        return None;
    }
    url.path().rsplit('/').next().map(|last| text(&percent_decode(last.as_bytes())))
}

/// `name` with nothing in it that could leave the directory, hide the file, or show as something else;
/// empty when nothing of it is left.
fn safe(name: &str) -> String {
    let name = name.trim_matches('.').replace(['/', '\\'], "_");
    if name.chars().all(|c| matches!(c, '-' | '_')) {
        return String::new();
    }
    let last = name.chars().count() - 1;
    name.chars()
        .enumerate()
        .map(|(i, c)| {
            // Blanks and `~` only where they would hide the name or stand for a home directory.
            let edge = (i == 0 || i == last) && (c.is_whitespace() || c == '~');
            if edge || c.is_control() || is_invisible(c) || ":*?\"<>|".contains(c) { '_' } else { c }
        })
        .collect()
}

/// Unicode format characters (category Cf) and others that draw nothing or turn the text around: with
/// U+202E, `cod<202E>txt.exe` reads `codexe.txt`.
fn is_invisible(c: char) -> bool {
    matches!(u32::from(c),
        0xAD | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x890..=0x891 | 0x8E2 | 0x180E | 0x200B..=0x200F
        | 0x2028..=0x202E | 0x2060..=0x206F | 0xFDD0..=0xFDEF | 0xFEFF | 0xFFF9..=0xFFFB | 0x110BD | 0x110CD
        | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0000..=0xE007F)
        || u32::from(c) & 0xFFFE == 0xFFFE
}

/// `name` with its type's extension when it has none.
fn with_extension(name: String, content_type: Option<&str>) -> String {
    if name.rfind('.').is_some_and(|at| at > 0 && at + 1 < name.len()) {
        return name;
    }
    match content_type.map(essence).as_deref().and_then(extension_of) {
        Some(extension) => format!("{name}.{extension}"),
        None => name,
    }
}

fn extension_of(essence: &str) -> Option<&'static str> {
    Some(match essence {
        "text/html" => "html",
        "text/plain" => "txt",
        "text/css" => "css",
        "text/csv" => "csv",
        "text/javascript" | "application/javascript" => "js",
        "text/xml" | "application/xml" => "xml",
        "text/calendar" => "ics",
        "application/json" => "json",
        "application/pdf" => "pdf",
        "application/zip" => "zip",
        "application/gzip" => "gz",
        "application/xhtml+xml" => "xhtml",
        "application/epub+zip" => "epub",
        "image/png" => "png",
        "image/jpeg" => "jpeg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/avif" => "avif",
        "image/svg+xml" => "svg",
        "image/bmp" => "bmp",
        "image/x-icon" => "ico",
        "audio/mpeg" => "mp3",
        "audio/wav" => "wav",
        "audio/ogg" => "ogg",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        _ => return None,
    })
}

/// A name's stem and its extension with the dot (`a.tar.gz` keeps both parts of a compressed archive's).
fn split_extension(name: &str) -> (&str, &str) {
    let Some(mut at) = name.rfind('.').filter(|at| *at > 0) else {
        return (name, "");
    };
    if matches!(name[at..].to_ascii_lowercase().as_str(), ".gz" | ".bz2" | ".xz" | ".z" | ".zst") {
        if let Some(inner) = name[..at].rfind('.').filter(|inner| *inner > 0 && (2..=5).contains(&(at - inner))) {
            at = inner;
        }
    }
    name.split_at(at)
}

/// `name` cut to what the disk takes, keeping its extension.
fn shortened(name: &str) -> String {
    numbered(name, "")
}

/// `name` with `number` before its extension, cut to what the disk takes.
fn numbered(name: &str, number: &str) -> String {
    let (stem, extension) = split_extension(name);
    if name.len() + number.len() <= MAX_NAME {
        return format!("{stem}{number}{extension}");
    }
    let cut = |s: &str, max: usize| {
        let mut end = max.min(s.len());
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s[..end].to_string()
    };
    let extension = cut(extension, 64);
    cut(stem, MAX_NAME - number.len() - extension.len()) + number + &extension
}

/// Take `name` in `dir`, or `name (1)` and so on when it is taken: an empty file no one else had.
pub fn claim(dir: &Path, name: &str) -> std::io::Result<PathBuf> {
    for n in 0..=100 {
        let path = dir.join(if n == 0 { name.to_string() } else { numbered(name, &format!(" ({n})")) });
        // `create_new` neither opens what is there nor follows a link.
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(Error::new(ErrorKind::AlreadyExists, format!("{name} and 100 copies of it are already there")))
}

fn trim(bytes: &[u8]) -> &[u8] {
    bytes.trim_ascii()
}

/// The header's `;`-separated parts; one inside quotes separates nothing.
fn split_parameters(value: &[u8]) -> Vec<&[u8]> {
    let (mut parts, mut from, mut quoted, mut escaped) = (Vec::new(), 0, false, false);
    for (i, b) in value.iter().enumerate() {
        match b {
            _ if escaped => escaped = false,
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            b';' if !quoted => {
                parts.push(&value[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&value[from..]);
    parts
}

fn unquote(value: &[u8]) -> Vec<u8> {
    let Some(inner) = value.strip_prefix(b"\"") else {
        return value.to_vec();
    };
    let mut out = Vec::with_capacity(inner.len());
    let mut bytes = inner.iter();
    while let Some(b) = bytes.next() {
        match b {
            b'"' => break,
            b'\\' => out.extend(bytes.next()),
            _ => out.push(*b),
        }
    }
    out
}

/// RFC 8187: `UTF-8''na%C3%AFve.txt`.
fn extended_value(value: &[u8]) -> Option<String> {
    let mut parts = value.splitn(3, |b| *b == b'\'');
    let (charset, _, encoded) = (parts.next()?, parts.next()?, parts.next()?);
    let bytes = percent_decode(encoded);
    let encoding = encoding_rs::Encoding::for_label(charset)?;
    encoding.decode_without_bom_handling_and_without_replacement(&bytes).map(|s| s.into_owned())
}

pub fn percent_decode(bytes: &[u8]) -> Vec<u8> {
    let hex = |b: Option<&u8>| b.and_then(|b| char::from(*b).to_digit(16)).map(|d| d as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match (bytes[i], hex(bytes.get(i + 1)), hex(bytes.get(i + 2))) {
            (b'%', Some(high), Some(low)) => {
                out.push(high << 4 | low);
                i += 3;
            }
            (b, ..) => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

/// UTF-8, else windows-1252 (every byte is something in it).
fn text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes).0.into_owned(),
    }
}

#[cfg(test)]
#[path = "download_name_tests.rs"]
mod tests;
