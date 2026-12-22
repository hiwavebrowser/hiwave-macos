//! The page a link straight to a video, an audio file, an image, a text or a JSON file opens. Their bytes
//! were parsed as HTML. The markup is Chrome for Testing 148's, measured
//! (`tools/parity_oracle/media_document_cases.mjs`).

use http::HeaderMap;
use rustkit_net::download_name::Disposition;
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DirectDocument {
    /// Video and audio alike: Chrome plays both in a `<video>`.
    Media,
    Image,
    Text,
    Json,
}

/// The page `headers` ask for, if not one of markup. `plays`: whether a media type can be played here;
/// one that cannot is a file to save.
pub(crate) fn of(headers: &HeaderMap, plays: impl Fn(&str) -> bool) -> Option<DirectDocument> {
    let attached = headers.get(http::header::CONTENT_DISPOSITION).is_some_and(|v| Disposition::parse(v.as_bytes()).attachment);
    let content_type = headers.get(http::header::CONTENT_TYPE)?.to_str().ok()?;
    let essence = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let (top, sub) = essence.split_once('/')?;
    match (top, sub) {
        _ if attached => None,
        ("video" | "audio", _) => plays(content_type).then_some(DirectDocument::Media),
        // An SVG is markup, and is still parsed as such.
        ("image", "svg+xml") => None,
        ("image", _) => Some(DirectDocument::Image),
        ("application", "json") => Some(DirectDocument::Json),
        (_, sub) if sub.ends_with("+json") => Some(DirectDocument::Json),
        ("text", "plain" | "css" | "javascript" | "markdown") | ("application", "javascript" | "x-javascript" | "ecmascript") => {
            Some(DirectDocument::Text)
        }
        _ => None,
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

impl DirectDocument {
    /// Whether the page shows its response's text, not the URL again.
    pub(crate) fn needs_text(self) -> bool {
        matches!(self, Self::Text | Self::Json)
    }

    pub(crate) fn markup(self, text: &str, url: &Url, content_type: &str) -> String {
        let src = escape(url.as_str());
        match self {
            Self::Media => format!(
                "<html><head><meta name=\"viewport\" content=\"width=device-width\"></head>\
                 <body style=\"margin: 0; background: rgb(0, 0, 0);\">\
                 <video controls=\"\" autoplay=\"\" name=\"media\" style=\"position: absolute; inset: 0; margin: auto; \
                 max-width: 100%; max-height: 100%;\"><source src=\"{src}\" type=\"{}\"></video></body></html>",
                escape(content_type)
            ),
            Self::Image => {
                let name = url.path_segments().and_then(|mut s| s.next_back()).unwrap_or("");
                let name = String::from_utf8_lossy(&rustkit_net::download_name::percent_decode(name.as_bytes())).into_owned();
                format!(
                    "<html style=\"height: 100%;\"><head><meta name=\"viewport\" content=\"width=device-width, minimum-scale=0.1\">\
                     <title>{}</title></head><body style=\"margin: 0px; height: 100%; background-color: rgb(14, 14, 14);\">\
                     <img style=\"display: block; margin: auto; max-width: 100%; max-height: 100%;\" src=\"{src}\"></body></html>",
                    escape(&name)
                )
            }
            Self::Text => format!(
                "<html><head><meta name=\"color-scheme\" content=\"light dark\"></head><body>\
                 <pre style=\"word-wrap: break-word; white-space: pre-wrap;\">{}</pre></body></html>",
                escape(text)
            ),
            Self::Json => format!(
                "<html><head><meta name=\"color-scheme\" content=\"light dark\"></head><body><pre>{}</pre></body></html>",
                escape(text)
            ),
        }
    }
}
