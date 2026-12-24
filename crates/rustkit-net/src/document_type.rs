//! What a navigation's response is shown as, by its type: the one decision for a top-level page and for an
//! iframe. Only HTML and XHTML are parsed as markup. Text, JSON, images and media are shown in a small
//! page of ours that holds their text or their URL, escaped. Anything else, and every attachment, is a
//! file and becomes no document.
//!
//! A missing or unknown type is sniffed (MIME Sniffing §7), unless the response says
//! `X-Content-Type-Options: nosniff`.

use encoding_rs::Encoding;
use http::{header, HeaderMap};
use url::Url;

use crate::download_name::{percent_decode, Disposition};
use crate::encoding;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentType {
    /// HTML or XHTML: parsed.
    Html,
    Text,
    Json,
    Image,
    /// Video and audio that can be played here.
    Media,
    /// Not shown.
    File,
}

/// How much of a body its type is sniffed from.
const SNIFFED: usize = 1445;

impl DocumentType {
    /// `plays`: whether a media type can be played here.
    pub fn of(headers: &HeaderMap, body: &[u8], plays: impl Fn(&str) -> bool) -> Self {
        Self::from_headers(headers, plays).unwrap_or_else(|| Self::from_body(headers, body))
    }

    /// The type, when the headers alone decide it. `None`: ask [`Self::of`] with the body.
    pub fn from_headers(headers: &HeaderMap, plays: impl Fn(&str) -> bool) -> Option<Self> {
        if is_attachment(headers) {
            return Some(Self::File);
        }
        let declared = declared_type(headers)?;
        let essence = essence(&declared);
        let (top, sub) = essence.split_once('/')?;
        Some(match (top, sub) {
            ("text", "html") | ("application", "xhtml+xml") => Self::Html,
            ("text", "plain") if may_be_binary(headers) => return None,
            ("application", "json") => Self::Json,
            (_, sub) if sub.ends_with("+json") => Self::Json,
            // An SVG too: shown as an image is.
            ("image", _) => Self::Image,
            ("video" | "audio", _) if plays(&declared) => Self::Media,
            // Text by name, but Chrome saves these.
            ("text", "csv" | "calendar" | "vcard" | "x-vcard") => Self::File,
            // XML is shown as its source.
            ("text" | "multipart", _) => Self::Text,
            ("application", "xml" | "javascript" | "ecmascript" | "x-javascript" | "x-ecmascript") => Self::Text,
            ("application", sub) if sub.ends_with("+xml") => Self::Text,
            _ => Self::File,
        })
    }

    fn from_body(headers: &HeaderMap, body: &[u8]) -> Self {
        let body = &body[..body.len().min(SNIFFED)];
        if nosniff(headers) {
            // Text at most. (Chrome shows even an image's bytes as text here; as a file they do no harm.)
            text_or_file(body)
        } else if declared_type(headers).is_some() {
            // Sent as plain text: an image is still shown as one, and nothing becomes markup.
            if is_image(body) { Self::Image } else { text_or_file(body) }
        } else {
            sniffed(body)
        }
    }

    /// Whether the page shows the response's text; the others ask for the URL again themselves.
    pub fn needs_text(self) -> bool {
        matches!(self, Self::Html | Self::Text | Self::Json)
    }

    /// `body` as text. HTML names its encoding in its markup too; any other text only in its type.
    pub fn text(self, headers: &HeaderMap, body: &[u8]) -> String {
        let declared = declared_type(headers);
        if self == Self::Html {
            return encoding::decode_html(body, declared.as_deref()).0;
        }
        let named = declared.as_deref().and_then(encoding::charset_param).and_then(|l| Encoding::for_label(l.as_bytes()));
        let fallback = if std::str::from_utf8(body).is_ok() { encoding_rs::UTF_8 } else { encoding_rs::WINDOWS_1252 };
        // A byte order mark counts before either.
        named.unwrap_or(fallback).decode(body).0.into_owned()
    }

    /// The markup of the document: `text` itself for HTML, else our page around it.
    pub fn markup(self, text: String, url: &Url) -> String {
        match self {
            Self::Html => text,
            // The parser drops a newline right after `<pre>`: ours, not the text's first.
            Self::Text => format!(
                "<html><head></head><body><pre style=\"word-wrap: break-word; white-space: pre-wrap;\">\n{}</pre></body></html>",
                escape(&text)
            ),
            Self::Json => format!(
                "<html><head></head><body><pre>\n{}</pre><div class=\"json-formatter-container\"></div></body></html>",
                escape(&text)
            ),
            Self::Image => {
                let name = url.path_segments().and_then(|mut s| s.next_back()).unwrap_or("");
                format!(
                    "<html><head><title>{}</title></head><body><img style=\"display: block;-webkit-user-select: none;\" src=\"{}\"></body></html>",
                    escape(&String::from_utf8_lossy(&percent_decode(name.as_bytes()))),
                    escape(url.as_str())
                )
            }
            // In the middle, never larger than the window. Chrome centres it with `position: absolute`,
            // `margin: auto` and a `max-height` in percent, which the layout here gives no height.
            Self::Media => format!(
                "<html><head><meta name=\"viewport\" content=\"width=device-width\"></head>\
                 <body style=\"margin: 0; height: 100vh; display: flex; align-items: center; justify-content: center; \
                 background: rgb(0, 0, 0);\"><video controls=\"\" autoplay=\"\" name=\"media\" \
                 style=\"flex: none; max-width: 100vw; max-height: 100vh;\" src=\"{}\"></video></body></html>",
                escape(url.as_str())
            ),
            Self::File => String::new(),
        }
    }
}

/// `text` as text or as a double- or single-quoted attribute value.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 16);
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn nosniff(headers: &HeaderMap) -> bool {
    let value = headers.get(header::X_CONTENT_TYPE_OPTIONS).and_then(|v| v.to_str().ok());
    value.and_then(|v| v.split(',').next()).is_some_and(|v| v.trim().eq_ignore_ascii_case("nosniff"))
}

/// The values servers send for a file they do not know (MIME Sniffing §4.6): plain text by these may be binary.
fn may_be_binary(headers: &HeaderMap) -> bool {
    const UNSURE: [&[u8]; 4] =
        [b"text/plain", b"text/plain; charset=ISO-8859-1", b"text/plain; charset=iso-8859-1", b"text/plain; charset=UTF-8"];
    let last = headers.get_all(header::CONTENT_TYPE).iter().next_back();
    !nosniff(headers) && last.is_some_and(|v| UNSURE.contains(&v.as_bytes()))
}

fn is_attachment(headers: &HeaderMap) -> bool {
    headers.get_all(header::CONTENT_DISPOSITION).iter().any(|value| Disposition::parse(value.as_bytes()).attachment)
}

/// The type without its parameters. It ends at a space or a comment too: `text/html charset=utf-8` is HTML.
fn essence(content_type: &str) -> String {
    content_type.trim().split([' ', '\t', ';', '(']).next().unwrap_or("").to_ascii_lowercase()
}

/// An HTTP token (RFC 9110 §5.6.2).
fn is_token(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// The response's type (Fetch "extract a MIME type"): the last one named, of several headers or of a list.
/// `None` for no type, and for the ones that mean none.
fn declared_type(headers: &HeaderMap) -> Option<String> {
    let named: Vec<String> = headers
        .get_all(header::CONTENT_TYPE)
        .iter()
        .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
        .flat_map(|v| split_list(&v))
        .filter(|v| {
            let essence = essence(v);
            essence != "*/*" && essence.split_once('/').is_some_and(|(top, sub)| is_token(top) && is_token(sub))
        })
        .collect();
    named.last().filter(|v| !matches!(essence(v).as_str(), "unknown/unknown" | "application/unknown")).cloned()
}

/// A header's comma-separated values (Fetch "get, decode, and split"). Inside quotes a comma separates
/// nothing, and a character after a backslash is only itself.
fn split_list(value: &str) -> Vec<String> {
    let (mut parts, mut quoted, mut escaped) = (vec![String::new()], false, false);
    for c in value.chars() {
        if c == ',' && !quoted {
            parts.push(String::new());
            continue;
        }
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            _ => {}
        }
        parts.last_mut().expect("never empty").push(c);
    }
    parts
}

fn text_or_file(body: &[u8]) -> DocumentType {
    let marked = [&b"\xFE\xFF"[..], b"\xFF\xFE", b"\xEF\xBB\xBF"].iter().any(|bom| body.starts_with(bom));
    // MIME Sniffing's "binary data byte".
    let binary = |b: &u8| matches!(b, 0x00..=0x08 | 0x0B | 0x0E..=0x1A | 0x1C..=0x1F);
    if marked || !body.iter().any(binary) {
        DocumentType::Text
    } else {
        DocumentType::File
    }
}

fn is_image(body: &[u8]) -> bool {
    const IMAGES: &[&[u8]] = &[b"GIF87a", b"GIF89a", b"\x89PNG\r\n\x1A\n", b"\xFF\xD8\xFF", b"\x00\x00\x01\x00", b"\x00\x00\x02\x00"];
    let webp = body.starts_with(b"RIFF") && body.get(8..14) == Some(b"WEBPVP");
    // `BM` alone also starts words: a bitmap's reserved bytes are zero.
    let bitmap = body.starts_with(b"BM") && body.get(6..10) == Some(&[0; 4]);
    webp || bitmap || IMAGES.iter().any(|magic| body.starts_with(magic))
}

/// The type of a body with none (MIME Sniffing §7.1).
fn sniffed(body: &[u8]) -> DocumentType {
    const TAGS: &[&str] = &[
        "<!DOCTYPE HTML", "<HTML", "<HEAD", "<SCRIPT", "<IFRAME", "<H1", "<DIV", "<FONT", "<TABLE", "<A", "<STYLE", "<TITLE", "<B",
        "<BODY", "<BR", "<P",
    ];
    let start = body.iter().position(|b| !matches!(b, b'\t' | b'\n' | 0x0C | b'\r' | b' ')).unwrap_or(body.len());
    let trimmed = &body[start..];
    let is_tag = |tag: &&str| {
        trimmed.get(..tag.len()).is_some_and(|b| b.eq_ignore_ascii_case(tag.as_bytes()))
            && matches!(trimmed.get(tag.len()), Some(b' ' | b'\t' | b'\n' | 0x0C | b'\r' | b'>'))
    };
    if TAGS.iter().any(|tag| is_tag(&tag)) || trimmed.starts_with(b"<!--") {
        return DocumentType::Html;
    }
    // Text to look at, but documents of another kind.
    if [&b"%PDF-"[..], b"%!PS-Adobe-"].iter().any(|magic| body.starts_with(magic)) {
        return DocumentType::File;
    }
    if is_image(body) {
        return DocumentType::Image;
    }
    text_or_file(body)
}

#[cfg(test)]
#[path = "document_type_tests.rs"]
mod tests;
