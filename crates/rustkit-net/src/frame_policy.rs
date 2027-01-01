//! Whether a document may be shown in a frame: by the policies of the page the
//! frame is in ([`FrameSrc`]: CSP `frame-src`), and by the response's own
//! headers ([`frame_embedding`]: CSP `frame-ancestors` and `X-Frame-Options`).
//!
//! The caller reads the headers and replaces a refused document. Expected
//! results are Chrome for Testing 148.0.7778.216's
//! (`tools/parity_oracle/frame_embed_policy_cases.json`, written by
//! `frame_embed_policy_log.mjs`, and `frame_src_cases.json`, written by
//! `frame_src_log.mjs`); `frame_policy_tests` runs every case.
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
//! - A source's scheme and port are matched together, as Chrome's
//!   `CheckCSPSource` does: `http` covers an `https` ancestor only where the
//!   port can follow it (no port, `*`, or 80 against 443), and port 80 covers
//!   443 only where the scheme is upgraded too. `'self'` is the response's
//!   origin read as such a source, so an `http` response on port 80 may be
//!   framed by the `https` document of its host on 443. `X-Frame-Options`
//!   compares origins exactly.
//! - `frame-src` matches its sources the same way, and compares paths too, but
//!   for a redirect's target. A policy without it asks `child-src`, then
//!   `default-src`.

use crate::security::Origin;
use url::Url;

/// What a document's policies say of the frames in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameSrc {
    /// The document the policies came with: `'self'`, and the scheme of a source that names none. Another one
    /// than the document they hold for when that is blank, and has them from its creator.
    document: Url,
    /// For each policy with a say, its sources.
    lists: Vec<Vec<Source>>,
}

impl FrameSrc {
    /// `policies`: the values of the document's `Content-Security-Policy` headers.
    pub fn new<'a>(document: &Url, policies: impl IntoIterator<Item = &'a str>) -> Self {
        FrameSrc { document: document.clone(), lists: Vec::new() }.and(policies)
    }

    /// With more policies: those of the document's `<meta>`s.
    pub fn and<'a>(mut self, policies: impl IntoIterator<Item = &'a str>) -> Self {
        let of = |policy| ["frame-src", "child-src", "default-src"].iter().find_map(|name| sources_of(policy, name));
        self.lists.extend(policies.into_iter().flat_map(|value| value.split(',')).filter_map(of));
        self
    }

    /// Whether a frame may ask for `url`. `redirected`: as a redirect's target, whose path is not compared.
    pub fn allows(&self, url: &Url, redirected: bool) -> bool {
        // `about:blank` and `about:srcdoc` make no request.
        if self.lists.is_empty() || url.scheme() == "about" {
            return true;
        }
        let (asked, own) = (Origin::from_url(url), Origin::from_url(&self.document));
        let path = (!redirected).then(|| url.path());
        self.lists.iter().all(|sources| sources.iter().any(|source| source.matches(&asked, url.scheme(), path, &own)))
    }
}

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
    let mut has_frame_ancestors = false;
    for policy in csp.iter().flat_map(|value| value.split(',')) {
        let Some(sources) = sources_of(policy, "frame-ancestors") else {
            continue;
        };
        has_frame_ancestors = true;
        if !ancestors().all(|a| sources.iter().any(|s| s.allows_ancestor(a, response))) {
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
    if has("sameorigin") && !ancestors().all(|a| a.same_origin(response)) {
        return FrameEmbedding::RefusedByXFrameOptions;
    }
    FrameEmbedding::Allowed
}

/// The source list of `policy`'s first directive of that name, if it has
/// one. Sources that do not parse are left out, so a list of only such
/// sources matches nothing.
fn sources_of(policy: &str, wanted: &str) -> Option<Vec<Source>> {
    for directive in policy.split(';') {
        let mut words = directive.split_ascii_whitespace();
        // Chrome drops a directive with any other character in it.
        let Some(name) = words.next().filter(|_| directive.is_ascii()) else { continue };
        if name.eq_ignore_ascii_case(wanted) {
            return Some(words.filter_map(Source::parse).collect());
        }
    }
    None
}

/// One source of a `frame-ancestors` or `frame-src` list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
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
        /// Percent-decoded.
        path: Vec<u8>,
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

/// How a source's scheme or port covers a URL's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cover {
    No,
    /// The same scheme, or the port the source names.
    Exact,
    /// The secure form of the source's: `http` for `https`, `ws` for `wss`, port 80 for 443.
    Upgrade,
    /// A port the source leaves open: `*`, or none where the URL is on its scheme's default port.
    AnyPort,
}

/// How a source's scheme `wanted` covers a URL's scheme `actual`.
fn scheme_cover(wanted: &str, actual: &str) -> Cover {
    if wanted == actual {
        Cover::Exact
    } else if matches!((wanted, actual), ("http", "https") | ("ws", "wss")) {
        Cover::Upgrade
    } else {
        Cover::No
    }
}

/// How a source's port covers a URL's port `actual`. `source_scheme` is the
/// scheme the source itself names, if any: with no port, its default port is
/// the source's.
fn port_cover(port: PortPattern, source_scheme: Option<&str>, actual: Option<u16>, actual_scheme: &str) -> Cover {
    let actual = actual.or_else(|| default_port(actual_scheme));
    let named = match port {
        PortPattern::Any => return Cover::AnyPort,
        PortPattern::Number(n) => Some(n),
        PortPattern::Default => None,
    };
    if named.is_some() && named == actual {
        return Cover::Exact;
    }
    if named.is_none() && actual == default_port(actual_scheme) {
        return Cover::AnyPort;
    }
    let named = named.or_else(|| source_scheme.and_then(default_port));
    if named == Some(80) && actual == Some(443) {
        return Cover::Upgrade;
    }
    Cover::No
}

/// Whether a scheme and a port cover a URL together: an upgraded scheme needs
/// a port that can follow it, and an upgraded port an upgraded scheme.
fn covers_together(scheme: Cover, port: Cover) -> bool {
    if scheme == Cover::No || port == Cover::No {
        return false;
    }
    if scheme == Cover::Upgrade && port == Cover::Exact {
        return false;
    }
    !(port == Cover::Upgrade && scheme != Cover::Upgrade)
}

/// `%XX` decoded; anything else as it is.
fn percent_decoded(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let hex = |at: usize| bytes.get(at).and_then(|b| char::from(*b).to_digit(16)).map(|digit| digit as u8);
    let (mut out, mut i) = (Vec::with_capacity(bytes.len()), 0);
    while let Some(&byte) = bytes.get(i) {
        match (byte, hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push(high * 16 + low);
                i += 3;
            }
            _ => {
                out.push(byte);
                i += 1;
            }
        }
    }
    out
}

fn is_scheme(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn is_host_label_text(s: &str) -> bool {
    // One dot may end the name: another host than the name without it.
    let s = s.strip_suffix('.').unwrap_or(s);
    !s.is_empty()
        && s.split('.').all(|label| !label.is_empty() && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

impl Source {
    fn parse(word: &str) -> Option<Self> {
        if word.eq_ignore_ascii_case("'self'") {
            return Some(Source::SelfOrigin);
        }
        // `'none'` beside other sources, and any other quoted keyword, is no source.
        if word.starts_with('\'') {
            return None;
        }
        if word == "*" {
            return Some(Source::Star);
        }
        if let Some(scheme) = word.strip_suffix(':') {
            return is_scheme(scheme).then(|| Source::Scheme(scheme.to_ascii_lowercase()));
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
            Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => (host, PortPattern::Number(port.parse().ok()?)),
            Some(_) => return None,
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
        let path = path.split(['?', '#']).next().unwrap_or("");
        Some(Source::Host { scheme, host, port, path: percent_decoded(path) })
    }

    /// Whether this source matches `ancestor`, for a response of origin `own`.
    /// An ancestor with an opaque origin matches no source.
    fn allows_ancestor(&self, ancestor: &Origin, own: &Origin) -> bool {
        // An ancestor is matched as its origin, whose path is "/".
        !ancestor.is_opaque() && self.matches(ancestor, "", Some("/"), own)
    }

    /// Whether this source matches a URL of `scheme`, `origin` and `path` (`None`: not compared), for a document
    /// of origin `own`. Only a scheme source matches a URL with an opaque origin (`data:`).
    fn matches(&self, origin: &Origin, scheme: &str, path: Option<&str>, own: &Origin) -> bool {
        let Origin::Tuple { scheme: a_scheme, host: a_host, port: a_port } = origin else {
            return matches!(self, Source::Scheme(named) if named == scheme);
        };
        let own_scheme = match own {
            Origin::Tuple { scheme, .. } => Some(scheme.as_str()),
            Origin::Opaque(_) => None,
        };
        match self {
            // The response's origin, read as a source with its scheme, host and port.
            Source::SelfOrigin => {
                let Origin::Tuple { scheme, host, port } = own else {
                    return false;
                };
                let Some(port) = port.or_else(|| default_port(scheme)) else {
                    return origin.same_origin(own);
                };
                host.eq_ignore_ascii_case(a_host)
                    && covers_together(
                        scheme_cover(scheme, a_scheme),
                        port_cover(PortPattern::Number(port), Some(scheme), *a_port, a_scheme),
                    )
            }
            Source::Star => {
                matches!(a_scheme.as_str(), "http" | "https" | "ws" | "wss") || own_scheme == Some(a_scheme.as_str())
            }
            Source::Scheme(scheme) => scheme_cover(scheme, a_scheme) != Cover::No,
            Source::Host { scheme, host, port, path: named } => {
                // The source's scheme, or the response's own when it names none.
                let Some(wanted) = scheme.as_deref().or(own_scheme) else {
                    return false;
                };
                if !covers_together(scheme_cover(wanted, a_scheme), port_cover(*port, scheme.as_deref(), *a_port, a_scheme)) {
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
                host_ok
                    && (named.is_empty()
                        || path.is_none_or(|path| {
                            let path = percent_decoded(path);
                            if named.ends_with(b"/") { path.starts_with(named) } else { path == *named }
                        }))
            }
        }
    }
}
