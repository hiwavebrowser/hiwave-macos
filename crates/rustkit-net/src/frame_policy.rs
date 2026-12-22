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
/// are `ancestors` (the parent first, the top-level document last).
///
/// `csp` holds the value of every `Content-Security-Policy` header of the
/// response (not the report-only ones); `x_frame_options` the value of every
/// `X-Frame-Options` header.
pub fn frame_embedding(
    response: &Origin,
    ancestors: &[Origin],
    csp: &[&str],
    x_frame_options: &[&str],
) -> FrameEmbedding {
    let mut has_frame_ancestors = false;
    for policy in csp.iter().flat_map(|value| value.split(',')) {
        let Some(sources) = frame_ancestors_of(policy) else {
            continue;
        };
        has_frame_ancestors = true;
        if !ancestors.iter().all(|a| sources.iter().any(|s| s.matches(a, response))) {
            return FrameEmbedding::RefusedByFrameAncestors;
        }
    }
    if has_frame_ancestors {
        return FrameEmbedding::Allowed;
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
    if has("sameorigin") && !ancestors.iter().all(|a| a.same_origin(response)) {
        return FrameEmbedding::RefusedByXFrameOptions;
    }
    FrameEmbedding::Allowed
}

/// The source list of `policy`'s first `frame-ancestors` directive, if it has
/// one. Sources that do not parse are left out, so a list of only such
/// sources matches nothing.
fn frame_ancestors_of(policy: &str) -> Option<Vec<AncestorSource>> {
    for directive in policy.split(';') {
        let mut words = directive.split_ascii_whitespace();
        let Some(name) = words.next() else { continue };
        if name.eq_ignore_ascii_case("frame-ancestors") {
            return Some(words.filter_map(AncestorSource::parse).collect());
        }
    }
    None
}

/// One source of a `frame-ancestors` list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum AncestorSource {
    /// `'self'`
    SelfOrigin,
    /// `*` alone: any host and port of a network scheme, or of the response's own scheme.
    Star,
    /// `http:`
    Scheme(String),
    /// `host`, `*.host`, or `*` with a scheme or port, with an optional scheme, port and path.
    Host {
        scheme: Option<String>,
        /// `None` for `*` (any host).
        host: Option<HostPattern>,
        port: PortPattern,
        path: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum HostPattern {
    Exact(String),
    /// `*.example.com`: any host that ends with `.example.com`.
    Subdomains(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PortPattern {
    /// No port given: the scheme's default port.
    Default,
    Any,
    Number(u16),
}

fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        _ => None,
    }
}

/// Whether a source's scheme `wanted` covers a URL's scheme `actual`: the
/// same scheme, or the secure form of it (`http` covers `https`).
fn scheme_covers(wanted: &str, actual: &str) -> bool {
    wanted == actual || matches!((wanted, actual), ("http", "https") | ("ws", "wss") | ("ws", "https") | ("ws", "http") | ("wss", "https"))
}

fn is_scheme(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn is_host_label_text(s: &str) -> bool {
    !s.is_empty()
        && s.split('.').all(|label| !label.is_empty() && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

impl AncestorSource {
    fn parse(word: &str) -> Option<Self> {
        if word.eq_ignore_ascii_case("'self'") {
            return Some(AncestorSource::SelfOrigin);
        }
        // `'none'` beside other sources, and any other quoted keyword, is no source.
        if word.starts_with('\'') {
            return None;
        }
        if word == "*" {
            return Some(AncestorSource::Star);
        }
        if let Some(scheme) = word.strip_suffix(':') {
            return is_scheme(scheme).then(|| AncestorSource::Scheme(scheme.to_ascii_lowercase()));
        }
        let (scheme, rest) = match word.split_once("://") {
            Some((scheme, rest)) => {
                if !is_scheme(scheme) {
                    return None;
                }
                (Some(scheme.to_ascii_lowercase()), rest)
            }
            None => (None, word),
        };
        let (authority, path) = match rest.find('/') {
            Some(at) => (&rest[..at], &rest[at..]),
            None => (rest, ""),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, "*")) => (host, PortPattern::Any),
            Some((host, port)) => (host, PortPattern::Number(port.parse().ok()?)),
            None => (authority, PortPattern::Default),
        };
        let host = if host == "*" {
            None
        } else if let Some(parent) = host.strip_prefix("*.") {
            if !is_host_label_text(parent) {
                return None;
            }
            Some(HostPattern::Subdomains(parent.to_ascii_lowercase()))
        } else {
            if !is_host_label_text(host) {
                return None;
            }
            Some(HostPattern::Exact(host.to_ascii_lowercase()))
        };
        Some(AncestorSource::Host { scheme, host, port, path: path.to_string() })
    }

    /// Whether this source matches `ancestor`, for a response of origin `own`.
    /// An ancestor with an opaque origin matches no source.
    fn matches(&self, ancestor: &Origin, own: &Origin) -> bool {
        let Origin::Tuple { scheme: a_scheme, host: a_host, port: a_port } = ancestor else {
            return false;
        };
        let own_scheme = match own {
            Origin::Tuple { scheme, .. } => Some(scheme.as_str()),
            Origin::Opaque(_) => None,
        };
        match self {
            AncestorSource::SelfOrigin => ancestor.same_origin(own),
            AncestorSource::Star => {
                matches!(a_scheme.as_str(), "http" | "https" | "ws" | "wss") || own_scheme == Some(a_scheme.as_str())
            }
            AncestorSource::Scheme(scheme) => scheme_covers(scheme, a_scheme),
            AncestorSource::Host { scheme, host, port, path } => {
                // The source's scheme, or the response's own when it names none.
                let scheme_ok = match (scheme.as_deref(), own_scheme) {
                    (Some(wanted), _) => scheme_covers(wanted, a_scheme),
                    (None, Some(own)) => scheme_covers(own, a_scheme),
                    (None, None) => false,
                };
                if !scheme_ok {
                    return false;
                }
                let a_host = a_host.to_ascii_lowercase();
                let host_ok = match host {
                    None => true,
                    Some(HostPattern::Exact(h)) => *h == a_host,
                    Some(HostPattern::Subdomains(parent)) => {
                        a_host.len() > parent.len() + 1
                            && a_host.ends_with(parent.as_str())
                            && a_host.as_bytes()[a_host.len() - parent.len() - 1] == b'.'
                    }
                };
                if !host_ok {
                    return false;
                }
                let port_ok = match port {
                    PortPattern::Any => true,
                    PortPattern::Number(n) => *a_port == Some(*n),
                    PortPattern::Default => *a_port == default_port(a_scheme),
                };
                // An ancestor is matched as its origin, whose path is "/".
                port_ok && (path.is_empty() || path == "/")
            }
        }
    }
}
