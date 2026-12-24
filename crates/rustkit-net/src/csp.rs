//! Content Security Policy Level 3: a document's policies, and whether they let a request go.
//!
//! One parser and one matcher for every directive. Expected answers are Chrome 148's
//! (docs/diagnostics/2026-12-21/csp_fetch_cft148.json, written by tools/parity_oracle/csp_fetch_log.mjs);
//! `csp_tests` runs every recorded row.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use http::HeaderMap;
use url::Url;

use crate::RequestDestination;

/// The kinds of request a policy governs, each named by its effective directive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FetchDirective {
    Connect,
    Font,
    Frame,
    Img,
    Manifest,
    Media,
    Object,
    ScriptElem,
    StyleElem,
    Worker,
}

impl FetchDirective {
    /// The directives that can answer, the first one a policy has being the one read.
    fn chain(self) -> &'static [&'static str] {
        match self {
            FetchDirective::Connect => &["connect-src", "default-src"],
            FetchDirective::Font => &["font-src", "default-src"],
            FetchDirective::Frame => &["frame-src", "child-src", "default-src"],
            FetchDirective::Img => &["img-src", "default-src"],
            FetchDirective::Manifest => &["manifest-src", "default-src"],
            FetchDirective::Media => &["media-src", "default-src"],
            FetchDirective::Object => &["object-src", "default-src"],
            FetchDirective::ScriptElem => &["script-src-elem", "script-src", "default-src"],
            FetchDirective::StyleElem => &["style-src-elem", "style-src", "default-src"],
            FetchDirective::Worker => &["worker-src", "child-src", "script-src", "default-src"],
        }
    }

    /// The effective directive's name, as a violation reports it.
    pub fn name(self) -> &'static str {
        self.chain()[0]
    }

    fn is_script(self) -> bool {
        matches!(self, FetchDirective::ScriptElem | FetchDirective::Worker)
    }

    /// The directive a request for `destination` answers to; `None` for a navigation.
    pub fn of(destination: RequestDestination) -> Option<Self> {
        Some(match destination {
            RequestDestination::Script => FetchDirective::ScriptElem,
            RequestDestination::Style => FetchDirective::StyleElem,
            RequestDestination::Image => FetchDirective::Img,
            RequestDestination::Font => FetchDirective::Font,
            RequestDestination::Video | RequestDestination::Audio => FetchDirective::Media,
            RequestDestination::Iframe => FetchDirective::Frame,
            RequestDestination::Fetch | RequestDestination::Xhr => FetchDirective::Connect,
            RequestDestination::Document | RequestDestination::Other => return None,
        })
    }
}

/// What a `<script>` or `<link>` says about its own request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ElementFetch {
    pub nonce: String,
    pub integrity: String,
    /// The parser made the element: `'strict-dynamic'` does not trust it.
    pub parser_inserted: bool,
    /// How many of the policies hold: markup before a `<meta>` policy is not held to it. `None`: all.
    pub in_force: Option<usize>,
}

/// A request's place under its document's policies.
#[derive(Debug, Clone)]
pub struct CspContext {
    pub csp: Arc<Csp>,
    /// Set when the destination alone does not say (a worker's script).
    pub directive: Option<FetchDirective>,
    pub element: ElementFetch,
}

impl CspContext {
    pub fn new(csp: Arc<Csp>) -> Self {
        CspContext { csp, directive: None, element: ElementFetch::default() }
    }

    /// Whether the policies let `url` be asked for as `destination`.
    pub fn check(&self, destination: RequestDestination, url: &Url, redirected: bool) -> Result<(), Violation> {
        match self.directive.or_else(|| FetchDirective::of(destination)) {
            Some(directive) => self.csp.check(directive, url, redirected, &self.element),
            None => Ok(()),
        }
    }
}

/// A refused request: the directive it answered to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Violation {
    pub directive: FetchDirective,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Policy {
    report_only: bool,
    /// Name (lower case) and value, the first of each name.
    directives: Vec<(String, SourceList)>,
}

/// A document's policies: its headers', then its `<meta>`s' in the order they came into force.
#[derive(Debug)]
pub struct Csp {
    page: Url,
    policies: RwLock<Arc<Vec<Policy>>>,
    /// What the element behind each script says, by the script's name or URL: its imports are fetched as it was.
    scripts: Mutex<HashMap<String, ElementFetch>>,
}

impl Csp {
    /// The policies of a document at `page` answered with `headers`.
    pub fn from_headers(page: &Url, headers: &HeaderMap) -> Self {
        let mut policies = Vec::new();
        for (name, report_only) in [("content-security-policy", false), ("content-security-policy-report-only", true)] {
            for value in headers.get_all(name) {
                let text = String::from_utf8_lossy(value.as_bytes());
                policies.extend(text.split(',').filter_map(|p| Policy::parse(p, report_only)));
            }
        }
        Csp { page: page.clone(), policies: RwLock::new(Arc::new(policies)), scripts: Mutex::default() }
    }

    /// The policies of a document without a response of its own (`about:blank`, `srcdoc`): its creator's as they
    /// are now, `'self'` included. What either adds later is its own.
    pub fn inherited(&self) -> Self {
        Csp { page: self.page.clone(), policies: RwLock::new(self.policies()), scripts: Mutex::default() }
    }

    /// One more policy, from a `<meta http-equiv=Content-Security-Policy>` in the document's head.
    pub fn add_meta(&self, content: &str) {
        let added: Vec<Policy> = content
            .split(',')
            .filter_map(|p| Policy::parse(p, false))
            .map(|mut policy| {
                policy.directives.retain(|(name, _)| !matches!(name.as_str(), "report-uri" | "frame-ancestors" | "sandbox"));
                policy
            })
            .collect();
        let mut policies = self.policies.write().unwrap_or_else(|e| e.into_inner());
        Arc::make_mut(&mut policies).extend(added);
    }

    fn policies(&self) -> Arc<Vec<Policy>> {
        self.policies.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// How many policies there are now, for [`ElementFetch::in_force`].
    pub fn len(&self) -> usize {
        self.policies().len()
    }

    pub fn is_empty(&self) -> bool {
        self.policies().is_empty()
    }

    /// `element` is behind the script that runs, or is imported, as `name`. The first one said stays, unless this
    /// one has a nonce and it had none.
    pub fn note_script(&self, name: &str, element: &ElementFetch) {
        if self.is_empty() {
            return;
        }
        let mut scripts = self.scripts.lock().unwrap_or_else(|e| e.into_inner());
        let known = scripts.entry(name.to_string()).or_insert_with(|| element.clone());
        if known.nonce.is_empty() && !element.nonce.is_empty() {
            *known = element.clone();
        }
    }

    /// What was noted for `name`; for a script nobody noted, nothing in its favour.
    pub fn script(&self, name: &str) -> ElementFetch {
        self.scripts.lock().unwrap_or_else(|e| e.into_inner()).get(name).cloned().unwrap_or_default()
    }

    /// `importer` asked for the module `url`: a static import is fetched as its importer's element is, an
    /// `import()` as a script no parser inserted, with the importer's nonce.
    pub fn note_import(&self, url: &str, importer: Option<&str>, dynamic: bool) {
        let from = importer.map(|name| self.script(name)).unwrap_or_default();
        let element = match dynamic {
            true => ElementFetch { nonce: from.nonce, ..ElementFetch::default() },
            false => ElementFetch { integrity: String::new(), ..from },
        };
        self.note_script(url, &element);
    }

    /// What `frame-ancestors` says of a response from this document's URL in a frame whose ancestors are at
    /// `ancestors` (`None`: an opaque origin): every enforced policy that has it has to match each of them.
    /// `None` when no enforced policy has it, and `X-Frame-Options` is to be asked.
    pub fn frame_ancestors(&self, ancestors: &[Option<Url>]) -> Option<bool> {
        let policies = self.policies();
        let mut lists = policies.iter().filter(|p| !p.report_only).filter_map(|p| p.list(&["frame-ancestors"])).peekable();
        lists.peek()?;
        // An ancestor is matched as its origin, whose path is "/".
        let origin = |url: &Url| url.join("/").unwrap_or_else(|_| url.clone());
        Some(lists.all(|list| {
            ancestors.iter().all(|a| a.as_ref().is_some_and(|url| list.names(&origin(url), false, &self.page, Ports::Paired)))
        }))
    }

    /// Whether every enforced policy lets `url` be asked for as `directive`. `redirected`: this is a later
    /// hop, whose path is not compared.
    pub fn check(
        &self,
        directive: FetchDirective,
        url: &Url,
        redirected: bool,
        element: &ElementFetch,
    ) -> Result<(), Violation> {
        let policies = self.policies();
        let held = policies.iter().take(element.in_force.unwrap_or(usize::MAX)).filter(|p| !p.report_only);
        for policy in held {
            if let Some(list) = policy.list(directive.chain()) {
                if !list.allows(directive, url, redirected, element, &self.page) {
                    // One line per refusal, read by tools/parity_oracle/csp_sites.mjs.
                    tracing::warn!(directive = directive.name(), url = %crate::url_for_log(url), "Refused by the Content Security Policy");
                    return Err(Violation { directive });
                }
            }
        }
        Ok(())
    }
}

impl Policy {
    fn parse(text: &str, report_only: bool) -> Option<Self> {
        let mut directives: Vec<(String, SourceList)> = Vec::new();
        for directive in text.split(';') {
            let mut words = directive.split_ascii_whitespace();
            let Some(name) = words.next().filter(|_| directive.is_ascii()) else { continue };
            let name = name.to_ascii_lowercase();
            if !directives.iter().any(|(n, _)| *n == name) {
                directives.push((name, SourceList::parse(words)));
            }
        }
        (!directives.is_empty()).then_some(Policy { report_only, directives })
    }

    fn list(&self, chain: &[&str]) -> Option<&SourceList> {
        chain.iter().find_map(|name| self.directives.iter().find(|(n, _)| n == name).map(|(_, list)| list))
    }
}

/// A directive's value as a source list. Words that are no source are left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct SourceList {
    any: bool,
    own_origin: bool,
    strict_dynamic: bool,
    nonces: Vec<String>,
    /// `sha256-…` with the base64url alphabet mapped to base64's.
    hashes: Vec<String>,
    sources: Vec<Source>,
}

impl SourceList {
    fn parse<'a>(words: impl Iterator<Item = &'a str>) -> Self {
        let mut list = SourceList::default();
        for word in words {
            if let Some(quoted) = word.strip_prefix('\'').and_then(|w| w.strip_suffix('\'')) {
                let lower = quoted.to_ascii_lowercase();
                if lower == "self" {
                    list.own_origin = true;
                } else if lower == "strict-dynamic" {
                    list.strict_dynamic = true;
                } else if lower.starts_with("nonce-") {
                    list.nonces.extend(Some(&quoted[6..]).filter(|v| is_base64_value(v)).map(str::to_string));
                } else {
                    list.hashes.extend(hash_source(quoted));
                }
            } else if word == "*" {
                list.any = true;
            } else {
                list.sources.extend(Source::parse(word));
            }
        }
        list
    }

    fn allows(&self, directive: FetchDirective, url: &Url, redirected: bool, element: &ElementFetch, page: &Url) -> bool {
        if matches!(directive, FetchDirective::ScriptElem | FetchDirective::StyleElem)
            && !element.nonce.is_empty()
            && self.nonces.contains(&element.nonce)
        {
            return true;
        }
        if directive.is_script() {
            if directive == FetchDirective::ScriptElem && self.integrity_is_listed(&element.integrity) {
                return true;
            }
            if self.strict_dynamic {
                return !element.parser_inserted;
            }
        }
        let ports = if directive == FetchDirective::Frame { Ports::Paired } else { Ports::Loose };
        self.names(url, redirected, page, ports)
    }

    /// Whether `*`, `'self'` or a scheme or host of the list matches `url`.
    fn names(&self, url: &Url, redirected: bool, page: &Url, ports: Ports) -> bool {
        if self.any && (matches!(url.scheme(), "http" | "https" | "ws" | "wss") || url.scheme() == page.scheme()) {
            return true;
        }
        (self.own_origin && is_own_origin(page, url, ports)) || self.sources.iter().any(|s| s.matches(url, redirected, page, ports))
    }

    /// Every hash of an `integrity` attribute is in the list, and it has one.
    fn integrity_is_listed(&self, integrity: &str) -> bool {
        let mut hashes = integrity
            .split_ascii_whitespace()
            .filter_map(|word| hash_source(word.split('?').next().unwrap_or(word)))
            .peekable();
        !self.hashes.is_empty() && hashes.peek().is_some() && hashes.all(|h| self.hashes.contains(&h))
    }
}

/// `1*( ALPHA / DIGIT / "+" / "/" / "-" / "_" )*2( "=" )`
fn is_base64_value(value: &str) -> bool {
    let body = value.trim_end_matches('=');
    !body.is_empty()
        && value.len() - body.len() <= 2
        && body.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_'))
}

fn hash_source(word: &str) -> Option<String> {
    let (algorithm, digest) = word.split_once('-')?;
    let algorithm = algorithm.to_ascii_lowercase();
    (matches!(algorithm.as_str(), "sha256" | "sha384" | "sha512") && is_base64_value(digest))
        .then(|| format!("{algorithm}-{}", digest.replace('-', "+").replace('_', "/")))
}

/// Which ports of a secure address an http source covers. Chrome checks navigations and subresources apart, and
/// the two differ (docs/diagnostics/2026-12-23/csp_ports_cft148.json).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ports {
    /// Subresources: port 443 of http covers https too, and `'self'` its secure form on the same port.
    Loose,
    /// `frame-src`, `form-action`, `frame-ancestors`: the scheme and the port are upgraded together or not at all.
    Paired,
}

/// `'self'`: the page's own origin, its secure form on the default ports, and its sockets.
fn is_own_origin(page: &Url, url: &Url, ports: Ports) -> bool {
    if page.host().is_none() || page.host() != url.host() {
        return false;
    }
    let scheme = match (page.scheme(), url.scheme()) {
        (a, b) if a == b => true,
        ("http", "https" | "ws" | "wss") | ("https", "wss") => true,
        _ => false,
    };
    let (own, asked) = (page.port_or_known_default(), url.port_or_known_default());
    let secured = page.scheme() == "http" && matches!(url.scheme(), "https" | "wss");
    let same_port = own == asked && !(secured && ports == Ports::Paired);
    scheme && (same_port || (secured && own == Some(80) && asked == Some(443)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    Scheme(String),
    Host { scheme: Option<String>, host: Host, port: Port, path: Vec<u8> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Host {
    Any,
    Exact(String),
    /// `.example.com`, for `*.example.com`.
    Under(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Port {
    Default,
    Any,
    Number(u16),
}

fn is_scheme(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

/// The scheme, or its secure form.
fn scheme_covers(source: &str, asked: &str) -> bool {
    source == asked || matches!((source, asked), ("http", "https") | ("ws", "wss"))
}

/// `%XX` decoded; anything else as it is.
fn percent_decoded(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |at: usize| bytes.get(at).and_then(|b| (*b as char).to_digit(16));
        match (bytes[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (b, _, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

impl Source {
    fn parse(word: &str) -> Option<Self> {
        if let Some(scheme) = word.strip_suffix(':').filter(|s| is_scheme(s)) {
            return Some(Source::Scheme(scheme.to_ascii_lowercase()));
        }
        let (scheme, rest) = match word.split_once("://") {
            Some((scheme, rest)) if is_scheme(scheme) => (Some(scheme.to_ascii_lowercase()), rest),
            Some(_) => return None,
            None => (None, word),
        };
        let (authority, path) = rest.find('/').map_or((rest, ""), |i| rest.split_at(i));
        let (host, port) = match authority.split_once(':') {
            Some((host, "*")) => (host, Port::Any),
            Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => (host, Port::Number(port.parse().ok()?)),
            Some(_) => return None,
            None => (authority, Port::Default),
        };
        // One dot may end the name; it is then another host than the name without it.
        let is_name = |name: &str| {
            name.strip_suffix('.').unwrap_or(name).split('.').all(|label| !label.is_empty() && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        };
        let host = match host.strip_prefix('*') {
            Some("") => Host::Any,
            Some(under) if under.strip_prefix('.').is_some_and(is_name) => Host::Under(under.to_ascii_lowercase()),
            None if is_name(host) => Host::Exact(host.to_ascii_lowercase()),
            _ => return None,
        };
        let path = percent_decoded(path.split(['?', '#']).next().unwrap_or(""));
        Some(Source::Host { scheme, host, port, path })
    }

    fn matches(&self, url: &Url, redirected: bool, page: &Url, ports: Ports) -> bool {
        let (scheme, host, port, path) = match self {
            Source::Scheme(scheme) => return scheme_covers(scheme, url.scheme()),
            Source::Host { scheme, host, port, path } => (scheme.as_deref().unwrap_or(page.scheme()), host, port, path),
        };
        let Some(asked_host) = url.host_str().filter(|_| scheme_covers(scheme, url.scheme())) else { return false };
        let host_ok = match host {
            Host::Any => true,
            Host::Exact(name) => name == asked_host,
            Host::Under(suffix) => asked_host.len() > suffix.len() && asked_host.ends_with(suffix.as_str()),
        };
        let asked = url.port_or_known_default();
        let upgraded = scheme != url.scheme();
        let port_ok = match port {
            Port::Any => true,
            // The secure form of a source is at the secure form of its port.
            Port::Number(n) if upgraded => (*n == 80 || (*n == 443 && ports == Ports::Loose)) && asked == Some(443),
            Port::Number(n) => asked == Some(*n),
            Port::Default => asked == Some(if matches!(url.scheme(), "https" | "wss") { 443 } else { 80 }),
        };
        let path_ok = redirected || path.is_empty() || {
            let asked = percent_decoded(url.path());
            if path.ends_with(b"/") { asked.starts_with(path) } else { asked == *path }
        };
        host_ok && port_ok && path_ok
    }
}

#[cfg(test)]
#[path = "csp_tests.rs"]
mod tests;
