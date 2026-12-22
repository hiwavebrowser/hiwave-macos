//! What a navigation's response is shown as, by its type: the one decision for a top-level page and for an
//! iframe. Only HTML and XHTML are parsed as markup. Text, JSON, images and media are shown in a small
//! page of ours that holds their text or their URL, escaped. Anything else, and every attachment, is a
//! file and becomes no document.
//!
//! A missing or unknown type is sniffed (MIME Sniffing §7), unless the response says
//! `X-Content-Type-Options: nosniff`.

use http::{header, HeaderMap};
use url::Url;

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
            // Servers send a file they do not know as plain text.
            ("text", "plain") if !nosniff(headers) => return None,
            ("application", "json") => Self::Json,
            (_, sub) if sub.ends_with("+json") => Self::Json,
            // An SVG too: shown as an image is.
            ("image", _) => Self::Image,
            ("video" | "audio", _) if plays(&declared) => Self::Media,
            // XML is shown as its source.
            ("text" | "multipart", _) => Self::Text,
            ("application", "xml" | "javascript" | "ecmascript" | "x-javascript" | "x-ecmascript") => Self::Text,
            ("application", sub) if sub.ends_with("+xml") => Self::Text,
            _ => Self::File,
        })
    }

    fn from_body(headers: &HeaderMap, body: &[u8]) -> Self {
        let body = &body[..body.len().min(SNIFFED)];
        // Plain text is never more than text; nor is a body with no type that is not to be guessed at.
        if nosniff(headers) || declared_type(headers).is_some() {
            text_or_file(body)
        } else {
            sniffed(body)
        }
    }

    /// Whether the page shows the response's text; the others ask for the URL again themselves.
    pub fn needs_text(self) -> bool {
        matches!(self, Self::Html | Self::Text | Self::Json)
    }

    /// The markup of the document: `text` itself for HTML, else our page around it.
    pub fn markup(self, text: String, url: &Url) -> String {
        match self {
            Self::Html => text,
            Self::Text => format!(
                "<html><head></head><body><pre style=\"word-wrap: break-word; white-space: pre-wrap;\">{}</pre></body></html>",
                escape(&text)
            ),
            Self::Json => format!(
                "<html><head></head><body><pre>{}</pre><div class=\"json-formatter-container\"></div></body></html>",
                escape(&text)
            ),
            Self::Image => {
                let name = url.path_segments().and_then(|mut s| s.next_back()).unwrap_or("");
                format!(
                    "<html><head><title>{}</title></head><body><img style=\"display: block;-webkit-user-select: none;\" src=\"{}\"></body></html>",
                    escape(name),
                    escape(url.as_str())
                )
            }
            Self::Media => format!(
                "<html><head><meta name=\"viewport\" content=\"width=device-width\"></head>\
                 <body style=\"margin: 0; background: rgb(0, 0, 0);\">\
                 <video controls=\"\" autoplay=\"\" name=\"media\" style=\"position: absolute; inset: 0; margin: auto; \
                 max-width: 100%; max-height: 100%;\" src=\"{}\"></video></body></html>",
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

/// Any `Content-Disposition` type but `inline` is an attachment (RFC 6266 §4.2). A header that starts with a
/// parameter has no type and is inline, as in Chrome.
fn is_attachment(headers: &HeaderMap) -> bool {
    headers.get_all(header::CONTENT_DISPOSITION).iter().any(|value| {
        let kind = value.as_bytes().split(|b| *b == b';').next().unwrap_or(b"").trim_ascii();
        !kind.is_empty() && !kind.contains(&b'=') && !kind.eq_ignore_ascii_case(b"inline")
    })
}

fn essence(content_type: &str) -> String {
    content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase()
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
            essence != "*/*" && essence.split_once('/').is_some_and(|(top, sub)| !top.is_empty() && !sub.is_empty())
        })
        .collect();
    named.last().filter(|v| !matches!(essence(v).as_str(), "unknown/unknown" | "application/unknown")).cloned()
}

/// A header's comma-separated values; a comma inside quotes separates nothing.
fn split_list(value: &str) -> Vec<String> {
    let (mut parts, mut quoted) = (vec![String::new()], false);
    for c in value.chars() {
        match c {
            ',' if !quoted => parts.push(String::new()),
            c => {
                quoted ^= c == '"';
                parts.last_mut().expect("never empty").push(c);
            }
        }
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
            && matches!(trimmed.get(tag.len()), Some(b' ' | b'>'))
    };
    if TAGS.iter().any(|tag| is_tag(&tag)) || trimmed.starts_with(b"<!--") {
        return DocumentType::Html;
    }
    const IMAGES: &[&[u8]] = &[b"GIF87a", b"GIF89a", b"\x89PNG\r\n\x1A\n", b"\xFF\xD8\xFF", b"BM", b"\x00\x00\x01\x00", b"\x00\x00\x02\x00"];
    let webp = body.starts_with(b"RIFF") && body.get(8..14) == Some(b"WEBPVP");
    if webp || IMAGES.iter().any(|magic| body.starts_with(magic)) {
        return DocumentType::Image;
    }
    text_or_file(body)
}

#[cfg(test)]
#[path = "document_type_tests.rs"]
mod tests;
