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

/// Whether a response from `response` may be shown in a frame whose ancestors
/// are `ancestors` (the parent first, the top-level document last). Not built
/// yet: every response is allowed.
pub fn frame_embedding(
    _response: &Origin,
    _ancestors: &[Origin],
    _csp: &[&str],
    _x_frame_options: &[&str],
) -> FrameEmbedding {
    FrameEmbedding::Allowed
}
