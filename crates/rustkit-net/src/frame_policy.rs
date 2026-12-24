//! Whether a response may be shown in a frame, by its own headers
//! (CROSS_ORIGIN_FRAMES section 5, checks 3 and 4): CSP `frame-ancestors`
//! and `X-Frame-Options`.
//!
//! Pure functions over the header values and the chain of ancestor origins;
//! the caller reads the headers and replaces a refused document. Expected
//! results are Chrome for Testing 148.0.7778.216's
//! (`tools/parity_oracle/frame_embed_policy_cases.json`, written by
//! `frame_embed_policy_log.mjs`); `frame_policy_tests` runs every case.
//!
//! The rules, as measured:
//! - Every enforced policy that has a `frame-ancestors` directive must match
//!   every ancestor, not only the parent. A header value holds one policy per
//!   comma-separated part; a policy's first `frame-ancestors` is the one read.
//! - `X-Frame-Options` is read only when no enforced policy has
//!   `frame-ancestors` (a report-only policy does not count).
//! - `X-Frame-Options` values from all headers form one set of tokens:
//!   `deny` refuses; several different tokens of which one is `deny`,
//!   `sameorigin` or `allowall` refuse; `sameorigin` needs every ancestor to
//!   be same-origin with the response; anything else (`ALLOW-FROM`, an
//!   unknown word) allows.
//! - Sources are matched by [`Csp::frame_ancestors`]. `X-Frame-Options` compares origins exactly.

use http::{HeaderMap, HeaderValue};
use url::Url;

use crate::csp::Csp;
use crate::security::Origin;

/// What the response's headers say about showing it in a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameEmbedding {
    /// The document may be shown.
    Allowed,
    /// An enforced `frame-ancestors` does not match an ancestor.
    RefusedByFrameAncestors,
    /// `X-Frame-Options` refuses.
    RefusedByXFrameOptions,
}

impl FrameEmbedding {
    /// Whether the document may be shown.
    pub fn is_allowed(self) -> bool {
        self == FrameEmbedding::Allowed
    }
}

/// Whether a response from `response` may be shown in a frame of the document
/// `parent`, whose own ancestors are `above` (nearest first, the top-level
/// document last; empty when the parent is the top-level document).
///
/// `csp` holds the value of every `Content-Security-Policy` header of the
/// response (not the report-only ones); `x_frame_options` the value of every
/// `X-Frame-Options` header.
pub fn frame_embedding(
    response: &Origin,
    parent: &Origin,
    above: &[Origin],
    csp: &[&str],
    x_frame_options: &[&str],
) -> FrameEmbedding {
    let ancestors = || std::iter::once(parent).chain(above);
    let mut headers = HeaderMap::new();
    for value in csp.iter().filter_map(|value| HeaderValue::from_bytes(value.as_bytes()).ok()) {
        headers.append(http::header::CONTENT_SECURITY_POLICY, value);
    }
    // A response with an opaque origin has no `'self'`, nor a scheme to lend a source.
    let own = url_of(response).unwrap_or_else(|| Url::parse("data:,").expect("a URL"));
    let chain: Vec<Option<Url>> = ancestors().map(url_of).collect();
    match Csp::from_headers(&own, &headers).frame_ancestors(&chain) {
        Some(true) => return FrameEmbedding::Allowed,
        Some(false) => return FrameEmbedding::RefusedByFrameAncestors,
        None => {}
    }

    let mut tokens: Vec<String> = Vec::new();
    for item in x_frame_options.iter().flat_map(|value| value.split(',')) {
        let token = item.trim_matches(|c: char| c == ' ' || c == '\t').to_ascii_lowercase();
        if !tokens.contains(&token) {
            tokens.push(token);
        }
    }
    let has = |word: &str| tokens.iter().any(|t| t == word);
    if has("deny") {
        return FrameEmbedding::RefusedByXFrameOptions;
    }
    if tokens.len() > 1 && (has("sameorigin") || has("allowall")) {
        return FrameEmbedding::RefusedByXFrameOptions;
    }
    if has("sameorigin") && !ancestors().all(|a| a.same_origin(response)) {
        return FrameEmbedding::RefusedByXFrameOptions;
    }
    FrameEmbedding::Allowed
}

/// The URL of an origin; `None` for an opaque one.
fn url_of(origin: &Origin) -> Option<Url> {
    let Origin::Tuple { scheme, host, port } = origin else { return None };
    Url::parse(&format!("{scheme}://{host}{}/", port.map(|port| format!(":{port}")).unwrap_or_default())).ok()
}
