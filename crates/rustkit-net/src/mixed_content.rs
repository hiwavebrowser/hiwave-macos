//! Mixed content (W3C Mixed Content; upgrades as Chrome 148 makes them): what a document from a secure
//! origin may ask of a URL that is not. The loader asks once for every request, and again at each redirect.
//! Expected answers: docs/diagnostics/2026-12-21/mixed_content_cft148.json.

use url::{Host, Url};

use crate::RequestDestination;

/// The document that holds what a request loads: for a frame's document, the one the frame is in. Only the
/// rules on what may be loaded into it (mixed content) read this. `Referer`, `Origin`, `Sec-Fetch-Site` and
/// cookies follow the document that asked (`Request::referrer`), which can be another one.
/// Every request says so: one that does not is refused.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Container {
    #[default]
    Unstated,
    /// No document: the browser itself.
    Browser,
    /// A document, by its URL (`None`: it has none).
    Document(Option<Url>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MixedContent {
    Allowed,
    /// Ask for this URL instead, and never for the one named.
    Upgraded(Url),
    Blocked,
}

/// What becomes of `document`'s request for `url` as `destination`; `redirected`: as a later hop of one.
pub fn mixed_content(document: &Url, url: &Url, destination: RequestDestination, redirected: bool) -> MixedContent {
    if document.scheme() != "https" || !is_insecure(url) || destination == RequestDestination::Document {
        return MixedContent::Allowed;
    }
    if !matches!(destination, RequestDestination::Image | RequestDestination::Video | RequestDestination::Audio) {
        return MixedContent::Blocked;
    }
    // What a redirect leads to loads as named.
    if redirected {
        return MixedContent::Allowed;
    }
    // An address has no https name to go to. (Chrome lets a private one through to its local network
    // permission; here no public page reaches a private address.)
    let mut upgraded = url.clone();
    if !matches!(url.host(), Some(Host::Domain(_))) || upgraded.set_scheme("https").is_err() {
        return MixedContent::Blocked;
    }
    MixedContent::Upgraded(upgraded)
}

/// A URL whose bytes cross the network in the clear: loopback's do not.
fn is_insecure(url: &Url) -> bool {
    let loopback = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(name)) => rustkit_http::is_local_name(name),
        None => false,
    };
    !matches!(url.scheme(), "https" | "wss" | "data" | "blob" | "about" | "file") && !loopback
}

#[cfg(test)]
#[path = "mixed_content_tests.rs"]
mod tests;
