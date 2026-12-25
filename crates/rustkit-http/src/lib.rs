//! # RustKit HTTP
//!
//! Minimal HTTP/1.1 client for the RustKit browser engine.
//!
//! This crate provides a simple async HTTP client, eliminating the need for
//! reqwest and its transitive dependencies. TLS is rustls with a
//! browser-typical client profile (ALPN h2+http/1.1 advertised, negotiated
//! http/1.1 fallback) — the network-lane change measured in exchange #276.

use std::io::{self, Write};
use std::time::Duration;

use bytes::Bytes;
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Version};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio_rustls::rustls::pki_types::ServerName;
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tracing::{debug, trace, warn};
use url::Url;

mod addr;
pub mod cookies;
pub mod same_site;
pub mod fetch_site;
pub mod websocket;
#[cfg(test)]
mod body_sink_tests;
#[cfg(test)]
mod cookies_persist_tests;
#[cfg(test)]
mod host_header_tests;
#[cfg(test)]
mod no_body_tests;
#[cfg(test)]
mod redirect_method_tests;
#[cfg(test)]
mod silence_tests;
pub use cookies::{CookieChange, CookieJar, CookieKey, CookieObserver, CookieSource, PersistentCookie, SameSite};
pub use same_site::{CookieSite, SiteAccess};
pub use addr::{is_local_name, is_public_ip, AddressPolicy, Resolve, ResolveFuture, SystemResolver};

/// The request that follows a redirect (Fetch "HTTP-redirect fetch", step 12), as Chrome 148 sends
/// it (measured with a form POST, 2026-12-09).
///
/// - A GET or HEAD with no body keeps its method (HEAD stays HEAD). It carries its Fetch Metadata and
///   Accept when the caller set them, its `Origin` when it had one (a cors request; see
///   [`origin_after_redirect`]), and with a [`RefererRule`] the Referer the rule gives the hop's URL.
///   Nothing else.
/// - A POST after a 301 or 302, and any method but GET or HEAD after a 303, becomes a GET with
///   no body, and drops the body's headers (Content-Type, Content-Length, Content-Encoding,
///   Content-Language, Content-Location) and Origin.
/// - Anything else (a 307 or 308, or a method the 301/302/303 rule leaves alone) keeps its method,
///   body and headers.
/// - The Cookie header is never carried (the jar sends each hop its own). Across origins
///   Authorization goes too, and an Origin that is kept reads `null`.
/// - The Referer of a request that keeps it: with a [`RefererRule`] (the request's referrer
///   policy), the rule applied again to the hop's URL, as Fetch's main fetch does on every hop
///   (POST-FORM-REFERRER). Without one, it shrinks to the origin alone across origins and goes on
///   an https to http downgrade.
/// What a request's Referer is for a URL: the request's referrer (the document URL) under its referrer
/// policy, or `None` for none. rustkit-net builds it from the request's policy, so each redirect hop
/// follows the policy as the first request did (Fetch main fetch, "determine request's referrer").
pub type RefererRule = Arc<dyn Fn(&Url) -> Option<String> + Send + Sync>;

/// The `Origin` a cors request sends on the hop `from` -> `to` (Fetch "HTTP-redirect fetch", the tainted
/// origin flag): `null` once a hop leaves the current URL's origin while the request's origin is not that
/// current origin, and `null` stays `null`; otherwise the request's origin. Chrome 148,
/// docs/diagnostics/2026-12-16/post-form-referrer/chrome-148-redirect-hop.json.
/// A check on each redirect response before it is followed: the hop's URL, the Origin the request was made
/// for at that hop ([`hop_origin`]: its chain's, `null` once tainted), and the redirect's own headers. `Err` stops the chain there with
/// [`HttpError::RedirectRefused`]: rustkit-net's CORS check on a CORS request (CORS-HOP-STOP; Fetch §4.4
/// HTTP-redirect fetch checks each response of a cors request).
pub type HopCheck = Arc<dyn Fn(&Url, &str, &HeaderMap) -> Result<(), String> + Send + Sync>;

/// The Origin a hop's CORS check judges (#2068 R1 6423985552): the chain's when the request has one (a cors
/// GET within its own origin goes without the header, and is still untainted), else the header the hop sent,
/// else `null`.
pub fn hop_origin(chain: Option<&OriginChain>, sent: &HeaderMap) -> String {
    match chain {
        Some(chain) => chain.value().to_string(),
        None => sent.get(http::header::ORIGIN).and_then(|v| v.to_str().ok()).unwrap_or("null").to_string(),
    }
}

/// Whether a hop sends and keeps cookies, asked once per hop in order (#1967 R1: Fetch judges a request's
/// credentials mode on every hop). Only consulted with a jar.
pub type CookieRule = Arc<dyn Fn(&Url) -> bool + Send + Sync>;

/// What a request's redirect hops follow besides the transport's own rules: each hop's Referer
/// ([`RefererRule`]), the check each redirect must pass before it is followed ([`HopCheck`]), and
/// whether each hop sends and keeps cookies ([`CookieRule`]). `None` keeps the default for each.
#[derive(Clone, Default)]
pub struct RedirectHooks {
    pub referer: Option<RefererRule>,
    pub check: Option<HopCheck>,
    pub cookies: Option<CookieRule>,
    /// Who asks, for `SameSite`. The default sends and keeps only `SameSite=None` cookies.
    pub site: CookieSite,
    /// The request is in cors mode (a script's fetch or XHR): its Origin follows the chain ([`OriginChain`]): a
    /// redirected GET carries it once any URL has been cross-origin to the request's origin, `null` once a hop
    /// taints it. A navigation (a form POST) or a no-cors request sends none on a GET a 301/302/303 makes of its
    /// POST (Fetch: a GET carries Origin only when its response tainting is cors). `false` by default.
    pub cors: bool,
}

/// A cors request's origin across its redirect chain (ORIGIN-REDIRECT-CHAIN, R2 6413898097 on #1998): the
/// request's own origin (the first hop's Origin), whether any URL in the chain has been cross-origin to it (Fetch:
/// the response tainting is then "cors", and a redirected GET carries Origin), and whether a hop tainted it
/// (Fetch "tainted origin": a redirect between two origins, from a URL not of the request's origin; then Origin is
/// `null`). Measured against Chrome for Testing 148: A > 302 B sends GET Origin A, A > 302 A > 302 B sends none to
/// A and A to B, A > 307 B sends POST A, B > 302 A sends GET `null`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OriginChain {
    origin: String,
    cross: bool,
    tainted: bool,
}

impl OriginChain {
    /// The chain of a request sent to `url` with these headers; `None` when it carries no Origin.
    pub fn start(headers: &HeaderMap, url: &Url) -> Option<Self> {
        let origin = headers.get(http::header::ORIGIN)?.to_str().ok()?.to_string();
        let tainted = origin == "null";
        let cross = url.origin().ascii_serialization() != origin;
        Some(Self { origin, cross, tainted })
    }

    /// Follow one redirect, `from` to `to`.
    pub fn hop(&mut self, from: &Url, to: &Url) {
        if from.origin() != to.origin() && from.origin().ascii_serialization() != self.origin {
            self.tainted = true;
        }
        if to.origin().ascii_serialization() != self.origin {
            self.cross = true;
        }
    }

    /// Whether any URL so far has been cross-origin to the request's origin.
    pub fn cross(&self) -> bool {
        self.cross
    }

    /// The Origin to send now: the request's origin, or `null` once tainted.
    pub fn value(&self) -> &str {
        if self.tainted {
            "null"
        } else {
            &self.origin
        }
    }
}

pub fn origin_after_redirect(origin: &str, from: &Url, to: &Url) -> String {
    let current = from.origin().ascii_serialization();
    if origin == "null" || (from.origin() != to.origin() && origin != current) {
        "null".to_string()
    } else {
        origin.to_string()
    }
}

pub fn redirect_request(
    method: &Method,
    status: StatusCode,
    headers: &HeaderMap,
    body: &Option<Bytes>,
    from: &Url,
    to: &Url,
    rule: Option<&RefererRule>,
    mut chain: Option<&mut OriginChain>,
) -> (Method, HeaderMap, Option<Bytes>) {
    use http::header::{
        AUTHORIZATION, CONTENT_ENCODING, CONTENT_LANGUAGE, CONTENT_LENGTH, CONTENT_LOCATION, CONTENT_TYPE, COOKIE,
        ORIGIN, PROXY_AUTHORIZATION, REFERER,
    };
    if let Some(chain) = chain.as_deref_mut() {
        chain.hop(from, to);
    }
    // A cors request's Origin for the next hop (see `OriginChain`): `Some(value)` to send, `None` to send none.
    let chain_origin = |method: &Method| {
        chain.as_deref().map(|c| {
            // Fetch: any method but GET and HEAD sends Origin, a same-origin one included (#2068 R1).
            (!matches!(*method, Method::GET | Method::HEAD) || c.cross())
                .then(|| HeaderValue::from_str(c.value()).ok())
                .flatten()
        })
    };
    if (method == Method::GET || method == Method::HEAD) && body.is_none() {
        let next = if method == Method::HEAD { Method::HEAD } else { Method::GET };
        // A request whose caller set its Fetch Metadata keeps it, and its Accept, across the hop:
        // a redirected script is still a script. `Sec-Fetch-Site` only loses trust along the chain.
        let mut kept = HeaderMap::new();
        if headers.contains_key("sec-fetch-dest") {
            for name in [
                "accept",
                "accept-language",
                "sec-fetch-dest",
                "sec-fetch-mode",
                "sec-fetch-user",
                "upgrade-insecure-requests",
            ] {
                if let Some(v) = headers.get(name) {
                    kept.insert(HeaderName::from_static(name), v.clone());
                }
            }
            if let Some(site) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
                kept.insert(
                    HeaderName::from_static("sec-fetch-site"),
                    HeaderValue::from_static(fetch_site::after_redirect(site, from, to)),
                );
            }
        }
        // A cors request keeps its Origin across the hop (the HOLD on #1967): without it, a server that
        // answers CORS only to an Origin refuses the redirected script. With its chain, the Origin is the
        // chain's, sent once any URL has been cross-origin (ORIGIN-REDIRECT-CHAIN).
        match chain_origin(&next) {
            Some(Some(value)) => {
                kept.insert(ORIGIN, value);
            }
            Some(None) => {}
            None => {
                if let Some(origin) = headers.get(ORIGIN).and_then(|v| v.to_str().ok()) {
                    if let Ok(value) = HeaderValue::from_str(&origin_after_redirect(origin, from, to)) {
                        kept.insert(ORIGIN, value);
                    }
                }
            }
        }
        if let Some(value) = rule.and_then(|rule| rule(to)).and_then(|v| HeaderValue::from_str(&v).ok()) {
            kept.insert(REFERER, value);
        }
        return (next, kept, None);
    }
    let code = status.as_u16();
    let becomes_get = ((code == 301 || code == 302) && method == Method::POST) || code == 303;
    let mut next = headers.clone();
    next.remove(COOKIE);
    let (next_method, next_body) = if becomes_get {
        for name in [CONTENT_TYPE, CONTENT_LENGTH, CONTENT_ENCODING, CONTENT_LANGUAGE, CONTENT_LOCATION] {
            next.remove(name);
        }
        // A navigation, a form's POST included, or a no-cors request sends no Origin on the GET (#1998 R2:
        // Chrome 148 form rows, docs/diagnostics/2026-12-17/form-redirect-origin); a cors request's is its
        // chain's, set below.
        next.remove(ORIGIN);
        (Method::GET, None)
    } else {
        (method.clone(), body.clone())
    };
    // Every hop recomputes Sec-Fetch-Site, a POST's (307/308) and a POST turned GET (301/302/303) too:
    // the least trusted relation over the chain (R2 on #1936).
    if let Some(site) = next.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
        let site = fetch_site::after_redirect(site, from, to);
        next.insert(HeaderName::from_static("sec-fetch-site"), HeaderValue::from_static(site));
    }
    if let Some(rule) = rule {
        match rule(to).and_then(|v| HeaderValue::from_str(&v).ok()) {
            Some(value) => next.insert(REFERER, value),
            None => next.remove(REFERER),
        };
    }
    if from.origin() != to.origin() {
        next.remove(AUTHORIZATION);
        next.remove(PROXY_AUTHORIZATION);
        // A navigation's Origin is `null` after a hop between origins (Chrome 148, a form's 307 to another
        // origin); a cors request's follows its chain instead (Fetch's tainted-origin rule).
        if chain.is_none() && next.contains_key(ORIGIN) {
            next.insert(ORIGIN, HeaderValue::from_static("null"));
        }
        let referer = next.get(REFERER).and_then(|v| v.to_str().ok()).and_then(|v| Url::parse(v).ok());
        if let Some(referer) = referer.filter(|_| rule.is_none()) {
            let downgrade = referer.scheme() == "https" && to.scheme() == "http";
            let origin = referer.origin();
            match HeaderValue::from_str(&format!("{}/", origin.ascii_serialization())) {
                Ok(value) if !downgrade && origin.is_tuple() => next.insert(REFERER, value),
                _ => next.remove(REFERER),
            };
        }
    }
    match chain_origin(&next_method) {
        Some(Some(value)) => {
            next.insert(ORIGIN, value);
        }
        Some(None) => {
            next.remove(ORIGIN);
        }
        None => {}
    }
    (next_method, next, next_body)
}

/// The transport's default for a known header, or `None` to send none. A caller that set
/// `Sec-Fetch-Dest` owns the request's Fetch Metadata (rustkit-net's `fetch_metadata`), so the
/// navigation defaults (`Upgrade-Insecure-Requests`, `Sec-Fetch-*`) stay off: a script, a stylesheet
/// or an XHR is not a top-level navigation (REQUEST-DEST-HEADERS).
fn header_default(name: &str, default: Option<&'static str>, headers: &HeaderMap) -> Option<&'static str> {
    let navigation_only = name == "upgrade-insecure-requests" || name.starts_with("sec-fetch-");
    if navigation_only && headers.contains_key("sec-fetch-dest") {
        None
    } else {
        default
    }
}

/// HTTP client errors.
#[derive(Error, Debug)]
pub enum HttpError {
    #[error("Invalid URL: {0}")]
    InvalidUrl(String),

    #[error("Connection failed: {0}")]
    ConnectionFailed(String),

    /// The host name did not resolve (or resolved to no address). The same
    /// text as [`ConnectionFailed`](Self::ConnectionFailed); its own variant
    /// so a caller tells the two apart without reading the text.
    #[error("Connection failed: {0}")]
    LookupFailed(String),

    #[error("TLS error: {0}")]
    TlsError(String),

    #[error("Request timeout")]
    Timeout,

    #[error("IO error: {0}")]
    IoError(#[from] std::io::Error),

    #[error("Invalid response: {0}")]
    InvalidResponse(String),

    #[error("Too many redirects")]
    TooManyRedirects,

    /// A redirect the request's [`HopCheck`] refused (a CORS request whose hop fails the CORS check):
    /// its target is never asked (CORS-HOP-STOP).
    #[error("Redirect refused: {0}")]
    RedirectRefused(String),

    #[error("Unsupported scheme: {0}")]
    UnsupportedScheme(String),

    #[error("Address not permitted: {0}")]
    AddressDenied(String),

    #[error("Response body exceeds {0} bytes")]
    BodyTooLarge(usize),

    #[error("Response headers exceed {0} bytes")]
    HeadersTooLarge(usize),
}

async fn tls_handshake(connector: &TlsConnector, host: &str, stream: TcpStream) -> Result<tokio_rustls::client::TlsStream<TcpStream>, HttpError> {
    // A URL writes an IPv6 address in brackets; the certificate check takes the address alone.
    let name = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    let server_name = ServerName::try_from(name.to_string())
        .map_err(|e| HttpError::TlsError(format!("invalid server name: {e}")))?;
    connector.connect(server_name, stream).await.map_err(handshake_error)
}

/// A failed handshake as our error. rustls writes a name mismatch with the host asked for and every
/// name in the certificate; errors are logged, so this one names none.
fn handshake_error(e: std::io::Error) -> HttpError {
    use tokio_rustls::rustls::{CertificateError, Error};
    HttpError::TlsError(match e.get_ref().and_then(|e| e.downcast_ref::<Error>()) {
        Some(Error::InvalidCertificate(
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. },
        )) => "the certificate is for another name".into(),
        _ => e.to_string(),
    })
}

/// HTTP response.
#[derive(Debug)]
pub struct Response {
    /// HTTP status code.
    pub status: StatusCode,
    /// HTTP version.
    pub version: Version,
    /// Response headers.
    pub headers: HeaderMap,
    /// Response body.
    pub body: Bytes,
    /// Final URL (after redirects).
    pub url: Url,
    /// Body bytes as they came over the wire, before any
    /// `Content-Encoding` was undone (`body.len()` after).
    pub encoded_body_size: u64,
    /// The redirects followed to get here, in order: each URL that answered
    /// with a redirect, and its status.
    pub redirect_chain: Vec<(Url, StatusCode)>,
    /// Each redirect response's headers, in the order of `redirect_chain`: a CORS request checks
    /// every hop (Fetch §4.4).
    pub redirect_headers: Vec<HeaderMap>,
}

impl Response {
    /// Get a header value as a string.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }

    /// Get content-length from headers.
    pub fn content_length(&self) -> Option<u64> {
        self.header("content-length").and_then(|s| s.parse().ok())
    }

    /// Get content-type from headers.
    pub fn content_type(&self) -> Option<&str> {
        self.header("content-type")
    }

    /// Check if response is success (2xx).
    pub fn is_success(&self) -> bool {
        self.status.is_success()
    }

    /// Get body as text.
    pub fn text(&self) -> Result<String, std::string::FromUtf8Error> {
        String::from_utf8(self.body.to_vec())
    }
}

pub use rustkit_common::identity;

/// HiWave's user agent: the one network identity profile
/// (docs/NETWORK_IDENTITY.md, `rustkit_common::identity`).
///
/// A Chromium-family compatibility string naming the pinned Chrome major,
/// with HiWave as the product token, and the same identity everywhere: this
/// header, its `Sec-CH-UA` client hints and the page's `navigator`. amazon's
/// WAF measurably scores UA/TLS coherence (diagnosis, exchange #276), and the
/// Safari 17.4 claim this replaced was incoherent with a rustls + h2 client
/// and with a navigator that said "RustKit/1.0".
pub fn default_user_agent() -> String {
    identity::user_agent().to_string()
}


/// The platform root store, loaded ONCE per process.
///
/// `rustls_native_certs::load_native_certs` walks the macOS keychain's trust
/// settings and costs SECONDS there. Loaded per `Client` (as #346 shipped
/// it) it added ~5 s to every engine start — measured by the trench as the
/// real-site board falling 16/30 -> 7/30 when develop picked #346 up, every
/// lost site a 30 s-budget timeout, not a block. Linux reads a bundle file
/// in milliseconds, which is why the author's probes never saw it: the
/// platform-verification gap the network lane declared on day one, now with
/// its first scar. Approach and measurements from Atlas's
/// rs-tls-roots-once (307fc8e), rebuilt here against post-#355 develop —
/// #355 already removed the second (per-connection) load site.
///
/// NET-LAZY-TLS: asked for on a client's first https connection, never when it is built. The
/// platform read runs on tokio's blocking pool, so the connecting runtime (the content thread's
/// current-thread one) keeps running; see [`RootsCell`] for the retries and the failure hold.
async fn platform_roots() -> Result<Arc<RootStore>, HttpError> {
    static ROOTS: std::sync::LazyLock<RootsCell> = std::sync::LazyLock::new(RootsCell::default);
    #[cfg(any(test, feature = "test-hooks"))]
    if let Some((cell, load)) = ROOTS_OVERRIDE.with(|o| o.borrow().as_ref().map(|(c, l, _)| (c.clone(), l.clone()))) {
        return cell.get(load, ROOT_LOAD_FAILURE_HOLD).await;
    }
    ROOTS.get(Arc::new(load_platform_roots), ROOT_LOAD_FAILURE_HOLD).await
}

/// One read of the platform's roots (blocking: the macOS keychain).
fn load_platform_roots() -> (RootStore, String) {
    let mut roots = RootStore::empty();
    let loaded = rustls_native_certs::load_native_certs();
    let mut rejected = 0usize;
    for cert in loaded.certs {
        // A single unparseable platform cert must not kill the store.
        if roots.add(cert).is_err() {
            rejected += 1;
        }
    }
    let mut diagnostics = String::new();
    if !loaded.errors.is_empty() || rejected > 0 {
        diagnostics = format!(
            "{} load errors, {} rejected certs, accepted {}",
            loaded.errors.len(),
            rejected,
            roots.len()
        );
        if let Some(first) = loaded.errors.first() {
            diagnostics.push_str(&format!(", first error: {first}"));
        }
        warn!(target: "rustkit_http::roots", "platform root load: {diagnostics}");
    }
    (roots, diagnostics)
}

type RootStore = tokio_rustls::rustls::RootCertStore;
/// One blocking read of a root store and why it is empty, if it is.
type RootsLoad = Arc<dyn Fn() -> (RootStore, String) + Send + Sync>;

/// NET-LAZY-TLS: how many times one load asks the platform before it fails, and the pauses
/// between: the macOS keychain read behind the roots fails now and then under load
/// ("failed to load user trust settings: I/O error") and answers on a second try.
const ROOT_LOAD_ATTEMPTS: usize = 3;
const ROOT_LOAD_RETRY_PAUSE: Duration = Duration::from_millis(50);
/// NET-LAZY-TLS (R1 on #1413): how long a failed load is the answer before the platform is asked
/// again, so K connections after a failure do not each pay the retries.
const ROOT_LOAD_FAILURE_HOLD: Duration = Duration::from_secs(1);

/// A root store: loaded once and kept for the process, or a failed load kept for a moment.
///
/// `state` is only ever locked for a read or a write, never across a load or a pause; `loading`
/// lets one load run at a time, and whoever waited for it takes its answer. A load asks the
/// platform up to [`ROOT_LOAD_ATTEMPTS`] times on the blocking pool, pausing with tokio's timer.
/// Only a usable store is kept: a transient platform failure (keychain busy under load) must not
/// turn every later handshake into an error, so a failure is the answer only for `hold`.
#[derive(Default)]
struct RootsCell {
    state: std::sync::Mutex<RootsState>,
    loading: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct RootsState {
    roots: Option<Arc<RootStore>>,
    failed: Option<(std::time::Instant, String)>,
}

impl RootsCell {
    fn known(&self, hold: Duration) -> Option<Result<Arc<RootStore>, HttpError>> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(roots) = &state.roots {
            return Some(Ok(roots.clone()));
        }
        match &state.failed {
            Some((at, why)) if at.elapsed() < hold => Some(Err(HttpError::TlsError(why.clone()))),
            _ => None,
        }
    }

    async fn get(&self, load: RootsLoad, hold: Duration) -> Result<Arc<RootStore>, HttpError> {
        if let Some(known) = self.known(hold) {
            return known;
        }
        let _one_load = self.loading.lock().await;
        if let Some(known) = self.known(hold) {
            return known;
        }
        let mut diagnostics = String::new();
        for attempt in 0..ROOT_LOAD_ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(ROOT_LOAD_RETRY_PAUSE * attempt as u32).await;
            }
            let load = load.clone();
            let (roots, why) = tokio::task::spawn_blocking(move || load())
                .await
                .map_err(|e| HttpError::TlsError(format!("platform root load did not finish: {e}")))?;
            if !roots.is_empty() {
                let roots = Arc::new(roots);
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                state.roots = Some(roots.clone());
                state.failed = None;
                return Ok(roots);
            }
            diagnostics = why;
        }
        let why = if diagnostics.is_empty() {
            "no usable platform root certificates".to_string()
        } else {
            format!("no usable platform root certificates ({diagnostics})")
        };
        self.state.lock().unwrap_or_else(|e| e.into_inner()).failed = Some((std::time::Instant::now(), why.clone()));
        Err(HttpError::TlsError(why))
    }
}

#[cfg(any(test, feature = "test-hooks"))]
type RootsOverride = Option<(Arc<RootsCell>, RootsLoad, Arc<std::sync::atomic::AtomicUsize>)>;

#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    /// NET-LAZY-TLS test seam: on this thread, loading the platform roots fails with this reason
    /// and counts the attempts (`fail_platform_roots_on_this_thread`).
    static ROOTS_OVERRIDE: std::cell::RefCell<RootsOverride> = const { std::cell::RefCell::new(None) };
}

/// The attempts to load the platform roots on this thread since
/// [`fail_platform_roots_on_this_thread`]; the override ends when this is dropped.
#[cfg(any(test, feature = "test-hooks"))]
#[doc(hidden)]
pub struct PlatformRootsProbe {
    loads: Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(any(test, feature = "test-hooks"))]
impl PlatformRootsProbe {
    /// How many times the platform roots were loaded for this thread's connections.
    pub fn loads(&self) -> usize {
        self.loads.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[cfg(any(test, feature = "test-hooks"))]
impl Drop for PlatformRootsProbe {
    fn drop(&mut self) {
        ROOTS_OVERRIDE.with(|o| *o.borrow_mut() = None);
    }
}

/// Test seam (NET-LAZY-TLS; the `test-hooks` feature, never in a shipped build): until the
/// returned probe is dropped, every load of the platform roots for a connection made ON THIS
/// THREAD finds none and fails with `reason` (the keychain read that flakes under load), and is
/// counted. Its own store and failure hold, outside the process cache. The override is read on
/// the connecting thread: a connection made on another thread (a multi-thread runtime's worker)
/// does not see it, and `loads() == 0` would then hold for the wrong reason, so use it with a
/// current-thread runtime.
#[cfg(any(test, feature = "test-hooks"))]
#[doc(hidden)]
pub fn fail_platform_roots_on_this_thread(reason: &str) -> PlatformRootsProbe {
    let loads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (counted, reason) = (loads.clone(), reason.to_string());
    let load: RootsLoad = Arc::new(move || {
        counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        (RootStore::empty(), reason.clone())
    });
    ROOTS_OVERRIDE.with(|o| *o.borrow_mut() = Some((Arc::new(RootsCell::default()), load, loads.clone())));
    PlatformRootsProbe { loads }
}

/// ALPN outcome of a TLS handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NegotiatedProtocol {
    H2,
    Http1,
}

/// HTTP client configuration.
#[derive(Clone)]
pub struct ClientConfig2 {
    /// User agent string.
    pub user_agent: String,
    /// Default request timeout.
    pub timeout: Duration,
    /// Maximum number of redirects to follow.
    pub max_redirects: usize,
    /// Whether to follow redirects.
    pub follow_redirects: bool,
}

impl Default for ClientConfig2 {
    fn default() -> Self {
        Self {
            user_agent: default_user_agent(),
            timeout: Duration::from_secs(30),
            max_redirects: 10,
            follow_redirects: true,
        }
    }
}

/// HTTP client.
#[derive(Clone)]
pub struct Client {
    config: ClientConfig2,
    address_policy: AddressPolicy,
    resolver: Arc<dyn Resolve>,
    max_body: Option<usize>,
    /// Where a response body goes as it arrives, instead of being kept ([`BodySink`]).
    sink: Option<Arc<SinkSlot>>,
    /// Where `Set-Cookie` goes and `Cookie` comes from, at every hop; `None`
    /// sends and keeps no cookies.
    cookies: Option<Arc<CookieJar>>,
    /// NET-LAZY-TLS: built on the first https connection (`tls_connector`), shared by the
    /// client's clones: a client that never speaks TLS (data:, blob:, file:, about:, plain http)
    /// never reads the platform roots.
    tls_connector: Arc<std::sync::Mutex<Option<TlsConnector>>>,
}

impl Client {
    /// Create a new HTTP client with default configuration.
    pub fn new() -> Result<Self, HttpError> {
        Self::with_config(ClientConfig2::default())
    }

    /// Create a new HTTP client with custom configuration.
    pub fn with_config(config: ClientConfig2) -> Result<Self, HttpError> {
        // rustls with a browser-typical client profile (network lane).
        //
        // MEASURED (2026-09-28 diagnosis, exchange #276): Cloudflare, Akamai
        // and DataDome default-deny known-library TLS ClientHellos at request
        // one; header shape and even real HTTP/2 do not flip the verdict, and
        // amazon actively punishes browser-claiming headers that ride a
        // library fingerprint. So the TLS layer is where coherence starts.
        // The old native-tls connector was built with `::new()` and sent NO
        // ALPN extension at all — an immediate tell.
        //
        // This is a WELL-FORMED MODERN CLIENT, not a Chrome imitation: rustls
        // already produces a contemporary extension set (X25519/P-256 key
        // shares, TLS 1.3 + 1.2, session tickets); we advertise ALPN
        // h2+http/1.1 like every current browser. If the peer selects h2 we
        // currently keep speaking HTTP/1.1 only when the peer permits it —
        // see `connect_tls`, which records the negotiated protocol so the
        // caller can refuse mismatches loudly instead of desyncing.
        Ok(Self {
            config,
            address_policy: AddressPolicy::default(),
            resolver: Arc::new(SystemResolver),
            max_body: None,
            sink: None,
            cookies: None,
            tls_connector: Arc::new(std::sync::Mutex::new(None)),
        })
    }

    /// NET-LAZY-TLS: the client's TLS connector, built on first use from the platform roots
    /// (loaded once per process, `platform_roots`). A failed load is this connection's error and
    /// is not kept: the next https connection tries again.
    async fn tls_connector(&self) -> Result<TlsConnector, HttpError> {
        // The slot is locked for a look or a store only, never across the load.
        if let Some(connector) = self.tls_connector.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            return Ok(connector.clone());
        }
        let roots = platform_roots().await?;

        // When multiple crypto providers (e.g. aws-lc-rs from rustkit-http and ring from
        // reqwest in the workspace) are active, rustls requires an explicit default provider
        // installed to avoid panicking on ClientConfig::builder().
        let _ = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().install_default();

        let mut tls_config = tokio_rustls::rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        // Browser-typical ALPN advertisement. http/1.1 first would be a lie
        // about preference; browsers prefer h2. Until this client SPEAKS h2,
        // connect_tls() falls back to a second, http/1.1-only handshake when
        // the peer selects h2 — an honest downgrade the peer agrees to, not
        // a silent protocol desync.
        tls_config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];

        let connector = TlsConnector::from(Arc::new(tls_config));
        let mut slot = self.tls_connector.lock().unwrap_or_else(|e| e.into_inner());
        // Two connections that built at once keep the first; both are the same configuration.
        Ok(slot.get_or_insert(connector).clone())
    }

    /// Open a TLS connection and report the ALPN-negotiated protocol.
    ///
    /// PR 1 of the network lane advertised h2 but re-handshook http/1.1-only
    /// when the peer selected it — disclosed as an odd, costly pattern.
    /// PR 2 removes it: the caller now SPEAKS whichever protocol was
    /// negotiated, h2 included, over this single handshake.
    async fn connect_tls(
        &self,
        host: &str,
        _addr: &str,
        stream: tokio::net::TcpStream,
    ) -> Result<(tokio_rustls::client::TlsStream<tokio::net::TcpStream>, NegotiatedProtocol), HttpError>
    {
        let tls_stream = tls_handshake(&self.tls_connector().await?, host, stream).await?;

        let negotiated = match tls_stream.get_ref().1.alpn_protocol() {
            Some(b"h2") => NegotiatedProtocol::H2,
            _ => NegotiatedProtocol::Http1,
        };
        Ok((tls_stream, negotiated))
    }

    /// TLS that offers HTTP/1.1 alone: an `Upgrade` has no meaning in HTTP/2.
    async fn connect_tls_http1(&self, host: &str, stream: TcpStream) -> Result<tokio_rustls::client::TlsStream<TcpStream>, HttpError> {
        let mut config = (**self.tls_connector().await?.config()).clone();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        tls_handshake(&TlsConnector::from(Arc::new(config)), host, stream).await
    }

    /// Create a client builder.
    pub fn builder() -> ClientBuilder {
        ClientBuilder::new()
    }

    /// The same client restricted to the given resolved-address policy.
    pub fn with_address_policy(mut self, policy: AddressPolicy) -> Self {
        self.address_policy = policy;
        self
    }

    /// The largest body this client takes.
    pub fn body_limit(&self) -> usize {
        body_cap(self.max_body)
    }

    /// Whether this client connects to any address ([`AddressPolicy::Any`]).
    pub fn reaches_any_address(&self) -> bool {
        matches!(self.address_policy, AddressPolicy::Any)
    }

    /// The same client with a different name resolver (tests, DoH later).
    pub fn with_resolver(mut self, resolver: Arc<dyn Resolve>) -> Self {
        self.resolver = resolver;
        self
    }

    /// Whether this client follows redirects itself.
    pub fn follows_redirects(&self) -> bool {
        self.config.follow_redirects
    }

    /// The same client, following redirects or not. With `false` a 3xx comes
    /// back as the response (status, `Location` and all) for the caller to
    /// vet and follow itself, hop by hop.
    pub fn with_follow_redirects(mut self, follow: bool) -> Self {
        self.config.follow_redirects = follow;
        self
    }

    /// The same client with this cookie jar, or with none.
    pub fn with_cookies(mut self, jar: Option<Arc<CookieJar>>) -> Self {
        self.cookies = jar;
        self
    }

    /// The jar this client sends and keeps cookies with.
    pub fn cookie_jar(&self) -> Option<&Arc<CookieJar>> {
        self.cookies.as_ref()
    }

    /// The same client, refusing any response body (after decoding) larger
    /// than `max` bytes with [`HttpError::BodyTooLarge`].
    pub fn with_max_body(mut self, max: usize) -> Self {
        self.max_body = Some(max);
        self
    }

    /// The same client, offering each response's body to `sink` as it arrives. The client's timeout
    /// then limits the time without a byte written, not the whole exchange: a download of any
    /// length may take as long as it keeps arriving.
    pub fn with_body_sink(mut self, sink: Arc<dyn BodySink>) -> Self {
        self.sink = Some(Arc::new(SinkSlot { sink, wrote: AtomicU64::new(0), jar: std::sync::Mutex::default() }));
        self
    }

    /// Resolve `host`, vet every address, connect to a vetted one.
    async fn connect(&self, host: &str, port: u16) -> Result<TcpStream, HttpError> {
        addr::connect_vetted(&*self.resolver, &self.address_policy, host, port).await
    }

    /// Perform a GET request.
    pub async fn get(&self, url: &str) -> Result<Response, HttpError> {
        self.request(Method::GET, url, HeaderMap::new(), None).await
    }

    /// Perform a POST request.
    pub async fn post(&self, url: &str, body: Bytes) -> Result<Response, HttpError> {
        self.request(Method::POST, url, HeaderMap::new(), Some(body))
            .await
    }

    /// Perform an HTTP request.
    pub async fn request(
        &self,
        method: Method,
        url: &str,
        headers: HeaderMap,
        body: Option<Bytes>,
    ) -> Result<Response, HttpError> {
        self.request_with_referer_rule(method, url, headers, body, None).await
    }

    /// [`Self::request`], with the rule that gives each redirect hop its Referer (see
    /// [`RefererRule`]); `None` keeps the default (the origin alone across origins).
    pub async fn request_with_referer_rule(
        &self,
        method: Method,
        url: &str,
        headers: HeaderMap,
        body: Option<Bytes>,
        rule: Option<RefererRule>,
    ) -> Result<Response, HttpError> {
        self.request_with_hooks(method, url, headers, body, RedirectHooks { referer: rule, ..RedirectHooks::default() })
            .await
    }

    /// [`Self::request`], with the [`RedirectHooks`] its hops follow.
    pub async fn request_with_hooks(
        &self,
        method: Method,
        url: &str,
        headers: HeaderMap,
        body: Option<Bytes>,
        hooks: RedirectHooks,
    ) -> Result<Response, HttpError> {
        let parsed_url = Url::parse(url).map_err(|e| HttpError::InvalidUrl(e.to_string()))?;
        let chain = if hooks.cors { OriginChain::start(&headers, &parsed_url) } else { None };
        self.request_url(method, parsed_url, headers, body, 0, hooks, chain).await
    }

    /// Internal request implementation with redirect counting.
    async fn request_url(
        &self,
        method: Method,
        url: Url,
        headers: HeaderMap,
        body: Option<Bytes>,
        redirect_count: usize,
        hooks: RedirectHooks,
        mut chain: Option<OriginChain>,
    ) -> Result<Response, HttpError> {
        if redirect_count > self.config.max_redirects {
            return Err(HttpError::TooManyRedirects);
        }

        let scheme = url.scheme();
        let host = url
            .host_str()
            .ok_or_else(|| HttpError::InvalidUrl("Missing host".to_string()))?;
        let port = url.port_or_known_default().unwrap_or(if scheme == "https" {
            443
        } else {
            80
        });

        debug!(method = %method, url = %url, "HTTP request");

        // The jar's cookies for this hop, if the hop sends any; a caller's own Cookie header stands.
        let jar = self.cookies.as_ref().filter(|_| hooks.cookies.as_ref().is_none_or(|sends| sends(&url)));
        let access = hooks.site.access(&url, &method);
        let mut headers = headers;
        if let Some(jar) = jar {
            if !headers.contains_key(http::header::COOKIE) {
                if let Some(value) = jar.header_for(&url, false, access).and_then(|v| HeaderValue::from_str(&v).ok()) {
                    headers.insert(http::header::COOKIE, value);
                }
            }
        }

        if let Some(slot) = &self.sink {
            *slot.jar() = jar.cloned().map(|jar| (jar, access));
        }
        let (status, response) = self.send_once(host, port, &method, &url, &headers, &body).await;
        debug!(target: "rustkit_http::answers", "{}", answer_line(&method, &url, status, response.is_ok()));
        let response = response?;

        // Every hop's Set-Cookie is kept, a redirect's included (a hop that sends no cookies keeps none).
        // With a sink they may be kept already ([`SinkSlot::takes`]).
        let jar = match &self.sink {
            Some(slot) => slot.jar().take(),
            None => jar.cloned().map(|jar| (jar, access)),
        };
        if let Some((jar, access)) = jar {
            keep_cookies(&jar, &url, &response.headers, access);
        }

        // Handle redirects
        if self.config.follow_redirects && response.status.is_redirection() {
            if let Some(location) = response.header("location") {
                let redirect_url = url
                    .join(location)
                    .map_err(|e| HttpError::InvalidUrl(e.to_string()))?;
                // CORS-HOP-STOP: a hop the check refuses ends the chain; its target is never asked.
                if let Some(check) = &hooks.check {
                    check(&url, &hop_origin(chain.as_ref(), &headers), &response.headers)
                        .map_err(HttpError::RedirectRefused)?;
                }
                if self.sink.as_ref().is_some_and(|slot| !slot.sink.follows(&redirect_url)) {
                    return Err(HttpError::RedirectRefused("the body is not wanted from there".into()));
                }
                debug!(from = %url, to = %redirect_url, "Following redirect");
                // The next hop's method, headers and body (Fetch "HTTP-redirect fetch"): see
                // `redirect_request`.
                let (next_method, next_headers, next_body) =
                    redirect_request(&method, response.status, &headers, &body, &url, &redirect_url, hooks.referer.as_ref(), chain.as_mut());
                let mut followed = Box::pin(self.request_url(
                    next_method,
                    redirect_url,
                    next_headers,
                    next_body,
                    redirect_count + 1,
                    hooks,
                    chain,
                ))
                .await?;
                followed.redirect_chain.insert(0, (url, response.status));
                followed.redirect_headers.insert(0, response.headers.clone());
                return Ok(followed);
            }
        }

        Ok(Response {
            status: response.status,
            version: response.version,
            headers: response.headers,
            body: response.body,
            url,
            encoded_body_size: response.encoded_len,
            redirect_chain: Vec::new(),
            redirect_headers: Vec::new(),
        })
    }

    /// Connects, sends and reads the answer, all within the timeout; with a sink it limits the time without
    /// a byte written ([`Self::with_body_sink`]). The status is there as soon as the headers came, also if
    /// the body then failed.
    async fn send_once(
        &self,
        host: &str,
        port: u16,
        method: &Method,
        url: &Url,
        headers: &HeaderMap,
        body: &Option<Bytes>,
    ) -> (Option<StatusCode>, Result<RawResponse, HttpError>) {
        let status = Arc::new(std::sync::OnceLock::new());
        let exchange = async {
            match url.scheme() {
                "https" => self.request_https(host, port, method, url, headers, body).await,
                "http" => self.request_http(host, port, method, url, headers, body).await,
                scheme => Err(HttpError::UnsupportedScheme(scheme.to_string())),
            }
        };
        let sent = async {
            let Some(slot) = &self.sink else {
                return timeout(self.config.timeout, exchange).await.map_err(|_| HttpError::Timeout)?;
            };
            let mut exchange = std::pin::pin!(exchange);
            loop {
                let before = slot.wrote.load(Ordering::Relaxed);
                match timeout(self.config.timeout, exchange.as_mut()).await {
                    Ok(done) => return done,
                    Err(_) if slot.wrote.load(Ordering::Relaxed) != before => {}
                    Err(_) => return Err(HttpError::Timeout),
                }
            }
        };
        let response = ANSWERED.scope(status.clone(), sent).await;
        (status.get().copied(), response)
    }

    /// HTTPS request.
    async fn request_https(
        &self,
        host: &str,
        port: u16,
        method: &Method,
        url: &Url,
        headers: &HeaderMap,
        body: &Option<Bytes>,
    ) -> Result<RawResponse, HttpError> {
        let addr = format!("{}:{}", host, port);
        let stream = self.connect(host, port).await?;

        let (tls_stream, negotiated) = self.connect_tls(host, &addr, stream).await?;

        match negotiated {
            NegotiatedProtocol::H2 => {
                self.send_request_h2(tls_stream, method, url, headers, body)
                    .await
            }
            NegotiatedProtocol::Http1 => {
                self.send_request(tls_stream, host, method, url, headers, body)
                    .await
            }
        }
    }

    /// Send one request over a freshly negotiated HTTP/2 connection.
    ///
    /// Real h2 (the `h2` crate over the rustls stream), not a facade: HPACK,
    /// flow control (capacity released as body chunks arrive), server
    /// half-close honored. One request per connection for now — matching the
    /// existing h1 path, which also reconnects per request; connection reuse
    /// is a lane follow-up for BOTH protocols, not an h2 regression.
    ///
    /// Connection-specific headers (Connection family) are h2-ILLEGAL and are
    /// not sent; the browser-shaped known set from the h1 emission carries
    /// over minus those, callers' headers after, all lowercase per RFC 9113.
    async fn send_request_h2<S>(
        &self,
        stream: S,
        method: &Method,
        url: &Url,
        headers: &HeaderMap,
        body: &Option<Bytes>,
    ) -> Result<RawResponse, HttpError>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let (mut send_request, connection) = h2_client_builder()
            .handshake(stream)
            .await
            .map_err(|e| HttpError::ConnectionFailed(format!("h2 handshake: {e}")))?;

        // Drive the connection; ends when the request completes and both
        // sides close. JoinHandle dropped deliberately: the task owns nothing
        // beyond the connection it is draining.
        tokio::spawn(async move {
            let _ = connection.await;
        });

        // `:authority` is host and port, without a user name (RFC 9113 8.3.1); h2 takes it from the URI as it stands.
        let mut target = url.clone();
        let _ = target.set_username("");
        let _ = target.set_password(None);
        let mut request = http::Request::builder()
            .method(method.clone())
            .uri(target.as_str())
            .version(http::Version::HTTP_2);

        // Browser-shaped known set, minus h2-illegal connection headers.
        for (name, value) in h2_request_headers(&self.config.user_agent, headers) {
            request = request.header(name, value);
        }

        let request = request
            .body(())
            .map_err(|e| HttpError::InvalidResponse(format!("h2 request build: {e}")))?;

        let has_body = body.is_some();
        let (response_fut, mut send_stream) = send_request
            .send_request(request, !has_body)
            .map_err(|e| HttpError::ConnectionFailed(format!("h2 send: {e}")))?;
        if let Some(b) = body {
            send_stream
                .send_data(b.clone(), true)
                .map_err(|e| HttpError::ConnectionFailed(format!("h2 body: {e}")))?;
        }

        let response = response_fut
            .await
            .map_err(h2_response_error)?;
        let status = response.status();
        answered(status);
        let mut response_headers = HeaderMap::new();
        for (name, value) in response.headers() {
            add_header(&mut response_headers, name.clone(), value.clone())?;
        }

        let mut recv = response.into_body();
        if let Some(slot) = self.sink.as_ref().filter(|slot| slot.takes(url, status, &response_headers)) {
            let mut encoded_len = 0;
            while let Some(chunk) = recv.data().await {
                let chunk = chunk.map_err(|e| HttpError::InvalidResponse(format!("h2 body read: {e}")))?;
                slot.write(&chunk)?;
                encoded_len += chunk.len() as u64;
                let _ = recv.flow_control().release_capacity(chunk.len());
            }
            return Ok(RawResponse {
                status,
                version: Version::HTTP_2,
                headers: response_headers,
                body: Bytes::new(),
                encoded_len,
            });
        }
        let mut collected: Vec<u8> = Vec::new();
        while let Some(chunk) = recv.data().await {
            let chunk = chunk.map_err(|e| HttpError::InvalidResponse(format!("h2 body read: {e}")))?;
            collected.extend_from_slice(&chunk);
            if collected.len() > body_cap(self.max_body) {
                return Err(HttpError::BodyTooLarge(body_cap(self.max_body)));
            }
            // Flow control: hand the window back or the peer stalls at 64KB.
            let _ = recv.flow_control().release_capacity(chunk.len());
        }

        let encoded_len = collected.len() as u64;
        let body = decode_content_encoding_capped(Bytes::from(collected), &mut response_headers, self.max_body)?;

        Ok(RawResponse {
            status,
            version: Version::HTTP_2,
            headers: response_headers,
            body,
            encoded_len,
        })
    }

    /// HTTP request.
    async fn request_http(
        &self,
        host: &str,
        port: u16,
        method: &Method,
        url: &Url,
        headers: &HeaderMap,
        body: &Option<Bytes>,
    ) -> Result<RawResponse, HttpError> {
        let stream = self.connect(host, port).await?;

        self.send_request(stream, host, method, url, headers, body)
            .await
    }

    /// Send HTTP request and read response.
    async fn send_request<S>(
        &self,
        stream: S,
        host: &str,
        method: &Method,
        url: &Url,
        headers: &HeaderMap,
        body: &Option<Bytes>,
    ) -> Result<RawResponse, HttpError>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        let (reader, mut writer) = tokio::io::split(stream);
        let mut reader = BufReader::new(reader);

        // Build request
        let path = if let Some(query) = url.query() {
            format!("{}?{}", url.path(), query)
        } else {
            url.path().to_string()
        };
        let path = if path.is_empty() { "/" } else { &path };

        // BROWSER-SHAPED EMISSION (network lane). The old block wrote five
        // Title-Case headers, `Accept: */*`, `Connection: close`, then every
        // caller header in lowercase after them — three tells in one block
        // (mixed casing, close-on-navigate, wildcard Accept). MEASURED
        // (#276): header shape alone does not unblock any WAF vendor, but
        // amazon scores header/TLS COHERENCE, so the shape ships together
        // with the rustls profile as one coherent client identity.
        //
        // Order and casing follow shipping browsers' HTTP/1.1 form. Caller
        // headers override any default; the ordered known set is emitted
        // first, remaining caller headers after, all in canonical casing.
        let mut request = Vec::new();
        writeln!(request, "{} {} HTTP/1.1\r", method, path)?;
        let own_host = host_and_port(url);
        let host_header = headers.get("host").and_then(|v| v.to_str().ok()).unwrap_or(&own_host);
        writeln!(request, "Host: {}\r", host_header)?;
        writeln!(request, "Connection: keep-alive\r")?;
        writeln!(request, "User-Agent: {}\r", self.config.user_agent)?;
        if identity::sends_client_hints(url.scheme(), host) {
            for (name, value) in identity::client_hint_headers(&self.config.user_agent).into_iter().flatten() {
                // Lowercase, as Chromium writes these on HTTP/1.1 (measured:
                // Chromium 143 to a loopback server).
                writeln!(request, "{}: {}\r", name, value)?;
            }
        }

        let canonical = |name: &str| -> String {
            // HTTP/1.1 browser casing: Title-Case per hyphenated segment,
            // with the Sec-* and *-CH-* families' internal caps preserved
            // by the segment rule itself.
            name.split('-')
                .map(|seg| {
                    let mut c = seg.chars();
                    match c.next() {
                        Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join("-")
        };

        // Known headers in browser order, caller value winning over default.
        const ORDERED: &[(&str, Option<&str>)] = &[
            (
                "accept",
                Some(
                    "text/html,application/xhtml+xml,application/xml;q=0.9,\
image/avif,image/webp,*/*;q=0.8",
                ),
            ),
            ("accept-language", None),
            ("accept-encoding", Some(ACCEPT_ENCODING)),
            ("upgrade-insecure-requests", Some("1")),
            ("sec-fetch-dest", Some("document")),
            ("sec-fetch-mode", Some("navigate")),
            ("sec-fetch-site", Some("none")),
            ("sec-fetch-user", Some("?1")),
            ("referer", None),
            ("cookie", None),
        ];
        // Fetch Metadata goes to potentially trustworthy URLs only (https, loopback), as in Chrome 148:
        // on plain http to anything else no Sec-Fetch-* is sent, the caller's included (R2 on #1936).
        let metadata_ok = identity::sends_client_hints(url.scheme(), host);
        let withheld = |name: &str| !metadata_ok && name.starts_with("sec-fetch-");
        let mut written: Vec<&str> = vec![];
        for (name, default) in ORDERED {
            if withheld(name) {
                written.push(name);
                continue;
            }
            let value = headers
                .get(*name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
                .or_else(|| {
                    // br and zstd go to potentially trustworthy URLs only (h2 is TLS, so always).
                    let default = if *name == "accept-encoding" { Some(accept_encoding_for(url)) } else { *default };
                    header_default(name, default, headers).map(str::to_string)
                });
            if let Some(v) = value {
                writeln!(request, "{}: {}\r", canonical(name), v)?;
                written.push(name);
            }
        }

        // Remaining caller headers, canonical casing, after the known set.
        for (name, value) in headers.iter() {
            if name.as_str() == "host"
                || written.contains(&name.as_str())
                || is_identity_header(name.as_str())
                || withheld(name.as_str())
            {
                continue;
            }
            if let Ok(v) = value.to_str() {
                writeln!(request, "{}: {}\r", canonical(name.as_str()), v)?;
            }
        }

        // Content-Length for body
        if let Some(b) = body {
            writeln!(request, "Content-Length: {}\r", b.len())?;
        }

        writeln!(request, "\r")?;

        // Send headers
        writer.write_all(&request).await?;

        // Send body
        if let Some(b) = body {
            writer.write_all(b).await?;
        }

        writer.flush().await?;

        // Read the status line and headers. Interim 1xx responses (100
        // Continue, 103 Early Hints) come ahead of the final one on the same
        // connection and are discarded with their headers (RFC 9110 §15.2);
        // 101 Switching Protocols is final.
        let mut room = HEAD_MAX;
        let (version, status, response_headers) = loop {
            let mut status_line = String::new();
            read_head_line(&mut reader, &mut status_line, &mut room).await?;
            let (version, status) = parse_status_line(&status_line)?;

            let mut response_headers = HeaderMap::new();
            loop {
                let mut line = String::new();
                read_head_line(&mut reader, &mut line, &mut room).await?;
                let line = line.trim();
                if line.is_empty() {
                    break;
                }

                if let Some((name, value)) = line.split_once(':') {
                    if let (Ok(n), Ok(v)) = (
                        HeaderName::try_from(name.trim()),
                        HeaderValue::try_from(value.trim()),
                    ) {
                        add_header(&mut response_headers, n, v)?;
                    }
                }
            }

            if status.is_informational() && status != StatusCode::SWITCHING_PROTOCOLS {
                trace!(status = %status, "Interim response skipped");
                continue;
            }
            break (version, status, response_headers);
        };
        let mut response_headers = response_headers;
        answered(status);

        // Read body. A response to HEAD, and any 1xx/204/304, ends at the
        // blank line whatever its Content-Length or Transfer-Encoding says
        // (RFC 9112 §6.3): reading on would wait forever on a keep-alive
        // connection (vk's adblock HEAD probe: 301 + chunked, no body).
        // Its headers are kept as sent, so no decoding either.
        let (body, encoded_len) = if response_has_no_body(method, status) {
            (Bytes::new(), 0)
        } else if let Some(slot) = self.sink.as_ref().filter(|slot| slot.takes(url, status, &response_headers)) {
            (Bytes::new(), sink_body(&mut reader, &response_headers, slot).await?)
        } else {
            let body = read_body(&mut reader, &response_headers, self.max_body).await?;
            let encoded_len = body.len() as u64;
            (decode_content_encoding_capped(body, &mut response_headers, self.max_body)?, encoded_len)
        };

        trace!(status = %status, body_len = body.len(), "Response received");

        Ok(RawResponse {
            status,
            version,
            headers: response_headers,
            body,
            encoded_len,
        })
    }
}

impl Default for Client {
    fn default() -> Self {
        Self::new().expect("Failed to create default HTTP client")
    }
}

/// Raw response (before redirect handling).
struct RawResponse {
    status: StatusCode,
    version: Version,
    headers: HeaderMap,
    body: Bytes,
    /// Body length before `Content-Encoding` was undone.
    encoded_len: u64,
}

impl RawResponse {
    /// Get a header value as a string.
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

/// Client builder for configuring HTTP client.
pub struct ClientBuilder {
    config: ClientConfig2,
    cookies: bool,
}

impl ClientBuilder {
    /// Create a new builder.
    pub fn new() -> Self {
        Self {
            config: ClientConfig2::default(),
            cookies: false,
        }
    }

    /// Set user agent.
    pub fn user_agent(mut self, user_agent: &str) -> Self {
        self.config.user_agent = user_agent.to_string();
        self
    }

    /// Set timeout.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.config.timeout = timeout;
        self
    }

    /// Set redirect policy.
    pub fn redirect(mut self, follow: bool, max: usize) -> Self {
        self.config.follow_redirects = follow;
        self.config.max_redirects = max;
        self
    }

    /// Keep and send cookies, in a jar of the client's own.
    pub fn cookie_store(mut self, enabled: bool) -> Self {
        self.cookies = enabled;
        self
    }

    /// Build the client.
    pub fn build(self) -> Result<Client, HttpError> {
        let jar = self.cookies.then(|| Arc::new(CookieJar::new()));
        Ok(Client::with_config(self.config)?.with_cookies(jar))
    }
}

impl Default for ClientBuilder {
    fn default() -> Self {
        Self::new()
    }
}

/// Parse HTTP status line.
fn parse_status_line(line: &str) -> Result<(Version, StatusCode), HttpError> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 2 {
        return Err(HttpError::InvalidResponse("Invalid status line".to_string()));
    }

    let version = match parts[0] {
        "HTTP/1.0" => Version::HTTP_10,
        "HTTP/1.1" => Version::HTTP_11,
        "HTTP/2" | "HTTP/2.0" => Version::HTTP_2,
        _ => Version::HTTP_11,
    };

    let status_code: u16 = parts[1]
        .parse()
        .map_err(|_| HttpError::InvalidResponse("Invalid status code".to_string()))?;

    let status = StatusCode::from_u16(status_code)
        .map_err(|_| HttpError::InvalidResponse("Invalid status code".to_string()))?;

    Ok((version, status))
}

/// The `Accept-Encoding` sent to a potentially trustworthy URL: Chrome 148's exact string
/// (ACCEPT-ENCODING 4a and 4b). `decode_content_encoding` undoes each of them,
/// capped; zstd frames are held to an 8 MiB window (`ZSTD_MAX_WINDOW`).
/// Bodies are decoded whole once read, not streamed.
const ACCEPT_ENCODING: &str = "gzip, deflate, br, zstd";
/// The `Accept-Encoding` sent to any other (plain-http) URL, as Chrome 148: middleboxes on plain http
/// mangle br and zstd.
const ACCEPT_ENCODING_PLAIN: &str = "gzip, deflate";

/// The `Accept-Encoding` a request to `url` is sent with unless the caller set one.
pub fn accept_encoding_for(url: &Url) -> &'static str {
    if identity::sends_client_hints(url.scheme(), url.host_str().unwrap_or("")) {
        ACCEPT_ENCODING
    } else {
        ACCEPT_ENCODING_PLAIN
    }
}

/// Connection-specific header fields (RFC 9113 §8.1.2) plus `host`
/// (carried by `:authority`). Must not appear on an HTTP/2 request.
fn is_h2_illegal_request_header(name: &str) -> bool {
    matches!(
        name,
        "connection"
            | "keep-alive"
            | "proxy-connection"
            | "transfer-encoding"
            | "upgrade"
            | "host"
    )
}

/// SETTINGS_INITIAL_WINDOW_SIZE the h2 client advertises: how many body bytes
/// one stream may receive before it must send WINDOW_UPDATE. The protocol
/// default is 65,535, which turned a 2.26 MB download into ~35 round trips
/// (H2-WINDOW-SIZE). Chrome advertises 6 MiB (6,291,456); we match it.
const H2_INITIAL_STREAM_WINDOW: u32 = 6 * 1024 * 1024;

/// Connection-level receive window, sent as a WINDOW_UPDATE on stream 0 right
/// after the preface (the connection window cannot be set via SETTINGS).
/// Chrome uses 15 MiB (15,728,640); we match it.
const H2_INITIAL_CONNECTION_WINDOW: u32 = 15 * 1024 * 1024;

/// The one h2 client configuration every h2 connection uses. The flow
/// control windows and the header list limit differ from h2's defaults: a response's headers keep to
/// the limit HTTP/1.1 has, [`HEAD_MAX`], which servers see as Chrome's own value. Max frame size stays at the
/// 16,384 default, which is also what Chrome advertises. Chrome's header table
/// size (65,536) is not mirrored: each h2
/// connection carries one request today, so a larger HPACK table buys nothing.
/// Capacity is released per received chunk in `send_request_h2`, so the window
/// refills as the body is read.
fn h2_client_builder() -> h2::client::Builder {
    let mut builder = h2::client::Builder::new();
    builder
        .initial_window_size(H2_INITIAL_STREAM_WINDOW)
        .initial_connection_window_size(H2_INITIAL_CONNECTION_WINDOW)
        .max_header_list_size(HEAD_MAX as u32);
    builder
}

/// Why no h2 response came. The h2 crate names a header list far over the limit; one a little over it
/// ends the stream with the same PROTOCOL_ERROR as malformed headers, so that case names both.
fn h2_response_error(error: h2::Error) -> HttpError {
    let text = error.to_string();
    if error.is_library() && ["header_list_way_too_large", "too_many_continuations"].iter().any(|t| text.contains(t)) {
        return HttpError::HeadersTooLarge(HEAD_MAX);
    }
    if error.is_library() && error.is_reset() && error.reason() == Some(h2::Reason::PROTOCOL_ERROR) {
        return HttpError::InvalidResponse(format!(
            "h2 response: its headers are malformed or exceed {HEAD_MAX} bytes: {error}"
        ));
    }
    HttpError::InvalidResponse(format!("h2 response: {error}"))
}

/// Headers the client's identity owns (`User-Agent` and the UA client
/// hints): a caller's copy is never sent, so a document's identity is the
/// one its client was built with (docs/NETWORK_IDENTITY.md, frozen per
/// document).
fn is_identity_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("user-agent") || name.to_ascii_lowercase().starts_with("sec-ch-ua")
}

/// What `Host` says for `url`: the host, and the port unless it is the scheme's own (a `Url` drops that one).
fn host_and_port(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    url.port().map_or_else(|| host.to_string(), |port| format!("{host}:{port}"))
}

/// Header pairs `send_request_h2` writes onto the request, in emission order.
/// Caller headers that are connection-specific, already emitted, or the
/// user-agent (set from config) are dropped.
fn h2_request_headers(user_agent: &str, headers: &HeaderMap) -> Vec<(HeaderName, HeaderValue)> {
    const ORDERED_H2: &[(&str, Option<&str>)] = &[
        (
            "accept",
            Some(
                "text/html,application/xhtml+xml,application/xml;q=0.9,\
image/avif,image/webp,*/*;q=0.8",
            ),
        ),
        ("accept-language", None),
        ("accept-encoding", Some(ACCEPT_ENCODING)),
        ("upgrade-insecure-requests", Some("1")),
        ("sec-fetch-dest", Some("document")),
        ("sec-fetch-mode", Some("navigate")),
        ("sec-fetch-site", Some("none")),
        ("sec-fetch-user", Some("?1")),
        ("referer", None),
        ("cookie", None),
    ];

    let mut out = Vec::new();
    out.push((
        HeaderName::from_static("user-agent"),
        HeaderValue::from_str(user_agent).unwrap_or_else(|_| HeaderValue::from_static("")),
    ));
    // h2 here is always TLS: a potentially trustworthy origin, so the
    // profile's low-entropy client hints ride with its UA.
    for (name, value) in identity::client_hint_headers(user_agent).into_iter().flatten() {
        out.push((
            HeaderName::from_static(name),
            HeaderValue::from_str(&value).unwrap_or_else(|_| HeaderValue::from_static("")),
        ));
    }
    let mut written: Vec<&str> = vec![];
    for (name, default) in ORDERED_H2 {
        // Same as before the extract: a non-UTF-8 caller value falls through
        // to the default (or is omitted when there is none).
        let value = headers
            .get(*name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
            .or_else(|| header_default(name, *default, headers).map(str::to_string));
        if let Some(v) = value {
            out.push((
                HeaderName::from_static(*name),
                HeaderValue::from_str(&v).unwrap_or_else(|_| HeaderValue::from_static("")),
            ));
            written.push(name);
        }
    }
    for (name, value) in headers.iter() {
        let n = name.as_str();
        if written.contains(&n) || is_h2_illegal_request_header(n) || is_identity_header(n) {
            continue;
        }
        out.push((name.clone(), value.clone()));
    }
    out
}

/// Undo the response's `Content-Encoding`, so callers always see the
/// resource's bytes. A decoded body drops `Content-Encoding` and
/// `Content-Length` (which described the encoded bytes).
///
/// A body cut off mid-stream keeps what decoded, as a truncated chunked
/// body does. An encoding we cannot undo is passed through untouched.
#[cfg(test)]
fn decode_content_encoding(body: Bytes, headers: &mut HeaderMap) -> Result<Bytes, HttpError> {
    decode_content_encoding_capped(body, headers, None)
}

/// The most a response body may decode to when the caller sets no cap of its
/// own (DECODE-CAP-ALWAYS): a few hundred compressed bytes can inflate to
/// gigabytes (a decompression bomb). Chrome 148 has no fixed decoded-size limit,
/// so this is a ceiling no real page body reaches, not a parity value. No
/// compression-ratio guard: zero-filled and repetitive real resources (wasm,
/// sparse data, sprite sheets) legitimately exceed any ratio a guard could use.
pub const DECODED_BODY_MAX: usize = 512 * 1024 * 1024;

/// The ceiling applied with no caller cap. Under `cfg(test)` 48 MiB: above the
/// largest real body these tests fetch (40 MB over h2), and small enough that
/// the bomb tests stay cheap; the production value is pinned by its own test.
#[cfg(not(test))]
const DEFAULT_DECODED_CAP: usize = DECODED_BODY_MAX;
#[cfg(test)]
const DEFAULT_DECODED_CAP: usize = 48 << 20;

/// The most a response body may be, raw or decoded: the caller's cap, else the default ceiling (DECODE-CAP-ALWAYS).
fn body_cap(max: Option<usize>) -> usize {
    max.unwrap_or(DEFAULT_DECODED_CAP)
}

/// As [`decode_content_encoding`], refusing to inflate past `max` bytes, or past
/// [`DECODED_BODY_MAX`] when the caller sets no cap (a small compressed body
/// must never become an unbounded allocation).
fn decode_content_encoding_capped(
    body: Bytes,
    headers: &mut HeaderMap,
    max: Option<usize>,
) -> Result<Bytes, HttpError> {
    use std::io::Read;
    let max = body_cap(max);
    let limit = (max as u64).saturating_add(1);

    let Some(encoding) = headers
        .get("content-encoding")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_ascii_lowercase())
    else {
        return Ok(body);
    };
    if body.is_empty() || encoding.is_empty() || encoding == "identity" {
        return Ok(body);
    }

    let mut out = Vec::new();
    let result = match encoding.as_str() {
        // GZIP-FIRST-MEMBER: the first member only, as Chrome 148 (what follows it is ignored, not decoded or an error).
        "gzip" | "x-gzip" => flate2::read::GzDecoder::new(&body[..]).take(limit).read_to_end(&mut out),
        // "deflate" is zlib-wrapped per RFC 9110, but some servers send raw
        // deflate; browsers accept both.
        "deflate" => match flate2::read::ZlibDecoder::new(&body[..]).take(limit).read_to_end(&mut out) {
            Ok(n) => Ok(n),
            Err(_) if out.is_empty() => {
                flate2::read::DeflateDecoder::new(&body[..]).take(limit).read_to_end(&mut out)
            }
            Err(e) => Err(e),
        },
        "br" => brotli_decompressor::Decompressor::new(&body[..], 4096).take(limit).read_to_end(&mut out),
        "zstd" => decode_zstd(&body, limit, &mut out),
        other => {
            warn!(encoding = other, "Unsupported Content-Encoding; body left encoded");
            return Ok(body);
        }
    };
    if out.len() > max {
        return Err(HttpError::BodyTooLarge(max));
    }
    if let Err(e) = result {
        let corrupt = e.get_ref().is_some_and(|inner| inner.is::<ZstdChecksumMismatch>() || inner.is::<ZstdCorrupt>());
        if out.is_empty() || corrupt {
            return Err(HttpError::InvalidResponse(format!(
                "Content-Encoding {encoding}: {e}"
            )));
        }
        warn!(%encoding, error = %e, decoded = out.len(), "Encoded body cut off; keeping what decoded");
    }
    headers.remove("content-encoding");
    headers.remove("content-length");
    Ok(Bytes::from(out))
}

/// The largest zstd window accepted: RFC 9659 §3 lets a client refuse frames whose window is over 8 MiB, and
/// Chrome does. The window is the decoder's allocation, so it is checked before any is made.
const ZSTD_MAX_WINDOW: u64 = 8 * 1024 * 1024;

/// A frame that carries a content checksum but was cut off before its four checksum bytes: ruzstd reads
/// them right after the last block, before that block's output can be drained, so up to a window of
/// output would be lost. Chrome 148 shows all of it. Decode the frame again with the checksum flag
/// cleared; when that decodes cleanly the only thing missing was the checksum, so `out` keeps the whole
/// frame and the body ends as cut off (the caller keeps the prefix with a warning). Otherwise None: the
/// first error stands.
fn zstd_without_checksum(frame: &[u8], room: u64, out: &mut Vec<u8>, before: usize) -> Option<std::io::Error> {
    use ruzstd::decoding::{FrameDecoder, StreamingDecoder};
    use std::io::Read;
    const CHECKSUM_FLAG: u8 = 0x04; // RFC 8878 §3.1.1.1.1: Frame_Header_Descriptor bit 2
    if frame.get(4).is_none_or(|d| d & CHECKSUM_FLAG == 0) {
        return None;
    }
    let mut copy = frame.to_vec();
    copy[4] &= !CHECKSUM_FLAG;
    let mut decoder = FrameDecoder::new();
    decoder.set_max_window_size(ZSTD_MAX_WINDOW);
    let mut src = &copy[..];
    let mut whole = Vec::new();
    StreamingDecoder::new_with_decoder(&mut src, decoder).ok()?.take(room).read_to_end(&mut whole).ok()?;
    // What is left can only be the part of the checksum that did arrive (under four bytes); more means
    // something else followed: not just a missing checksum. Output that reached the cap is handed back
    // too, so the caller's cap check (which comes first) reports `BodyTooLarge`.
    if src.len() >= 4 && (whole.len() as u64) < room {
        return None;
    }
    out.truncate(before);
    out.extend_from_slice(&whole);
    Some(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "zstd frame cut off before its checksum"))
}

/// A zstd frame whose content checksum does not match what it decoded to: the body fails whole, even with
/// output decoded (Chrome 148: net::ERR_CONTENT_DECODING_FAILED, nothing shown).
#[derive(Debug)]
struct ZstdChecksumMismatch;

impl std::fmt::Display for ZstdChecksumMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("content checksum mismatch")
    }
}

impl std::error::Error for ZstdChecksumMismatch {}

/// A zstd body that is corrupt, not cut off (#1944 R1): Chrome 148 fails the whole response, even when
/// earlier frames decoded; only input that ran out keeps what decoded.
#[derive(Debug)]
struct ZstdCorrupt(String);

impl std::fmt::Display for ZstdCorrupt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ZstdCorrupt {}

/// True when the error, or anything in its source chain, is input that ran out (ruzstd reads its source
/// with `read_exact`, so a body cut off anywhere ends in `UnexpectedEof`).
fn ran_out(e: &(dyn std::error::Error + 'static)) -> bool {
    let mut cur = Some(e);
    while let Some(x) = cur {
        if let Some(io) = x.downcast_ref::<std::io::Error>() {
            if io.kind() == std::io::ErrorKind::UnexpectedEof {
                return true;
            }
            if let Some(inner) = io.get_ref() {
                cur = Some(inner);
                continue;
            }
        }
        cur = x.source();
    }
    false
}

/// A zstd decoding error as the caller judges it: cut off (kept prefix) or corrupt (the body fails).
fn zstd_error(e: &(dyn std::error::Error + 'static)) -> std::io::Error {
    if ran_out(e) {
        std::io::Error::new(std::io::ErrorKind::UnexpectedEof, e.to_string())
    } else {
        std::io::Error::new(std::io::ErrorKind::InvalidData, ZstdCorrupt(e.to_string()))
    }
}

/// Decode a zstd body (RFC 8878) into `out`, frame after frame (skippable frames skipped), reading at most
/// `limit` decoded bytes. Every frame's window is held to [`ZSTD_MAX_WINDOW`].
fn decode_zstd(body: &[u8], limit: u64, out: &mut Vec<u8>) -> std::io::Result<usize> {
    use ruzstd::decoding::errors::{FrameDecoderError, ReadFrameHeaderError};
    use ruzstd::decoding::{FrameDecoder, StreamingDecoder};
    use std::io::Read;
    let start = out.len();
    let mut src = body;
    while !src.is_empty() && (out.len() as u64) < limit {
        let frame_start = src;
        let mut frame = FrameDecoder::new();
        frame.set_max_window_size(ZSTD_MAX_WINDOW);
        match StreamingDecoder::new_with_decoder(&mut src, frame) {
            Ok(mut decoder) => {
                let room = limit - out.len() as u64;
                let before = out.len();
                if let Err(e) = (&mut decoder).take(room).read_to_end(out) {
                    return Err(zstd_without_checksum(frame_start, room, out, before).unwrap_or_else(|| zstd_error(&e)));
                }
                // Read to its end (not stopped by the cap): a frame carrying a content checksum must match
                // it, as in Chrome. A frame cut off before its checksum fails above and keeps its prefix.
                let frame = decoder.into_frame_decoder();
                if (out.len() as u64) < limit {
                    if let (Some(sent), Some(got)) = (frame.get_checksum_from_data(), frame.get_calculated_checksum()) {
                        if sent != got {
                            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, ZstdChecksumMismatch));
                        }
                    }
                }
            }
            Err(FrameDecoderError::ReadFrameHeaderError(ReadFrameHeaderError::SkipFrame { length, .. })) => {
                let skip = usize::try_from(length).unwrap_or(usize::MAX);
                if skip > src.len() {
                    return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "zstd skippable frame cut off"));
                }
                src = &src[skip..];
            }
            Err(e) => return Err(zstd_error(&e)),
        }
    }
    Ok(out.len() - start)
}

/// RFC 9112 §6.3: these responses carry no body regardless of framing headers.
fn response_has_no_body(method: &Method, status: StatusCode) -> bool {
    *method == Method::HEAD
        || status.is_informational()
        || status == StatusCode::NO_CONTENT
        || status == StatusCode::NOT_MODIFIED
}

/// The most a response's status line and headers may take, interim 1xx responses included: Chrome's
/// limit (256 KiB, net::ERR_RESPONSE_HEADERS_TOO_BIG).
const HEAD_MAX: usize = 256 * 1024;
/// The most one chunk-size line, with its extensions, may take.
const CHUNK_LINE_MAX: usize = 16 * 1024;

/// Adds one of a response's headers. A map holds a limited number of names; more is too large a head.
fn add_header(headers: &mut HeaderMap, name: HeaderName, value: HeaderValue) -> Result<(), HttpError> {
    headers.try_append(name, value).map(|_| ()).map_err(|_| HttpError::HeadersTooLarge(HEAD_MAX))
}

/// A chunk-size line that is too long is a broken body, not a large head.
fn chunk_line_error(error: HttpError) -> HttpError {
    match error {
        HttpError::HeadersTooLarge(_) => HttpError::InvalidResponse("a chunk-size line is too long".into()),
        other => other,
    }
}

/// `read_line`, taking its bytes from `room`: a server that never ends a line, or never ends its
/// headers, gets an error and not all of memory.
async fn read_head_line<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    line: &mut String,
    room: &mut usize,
) -> Result<usize, HttpError> {
    let read = (&mut *reader).take(*room as u64).read_line(line).await?;
    *room -= read;
    if *room == 0 && !line.ends_with('\n') {
        return Err(HttpError::HeadersTooLarge(HEAD_MAX));
    }
    Ok(read)
}

/// Read response body based on headers.
async fn read_body<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    headers: &HeaderMap,
    max: Option<usize>,
) -> Result<Bytes, HttpError> {
    // The cap holds with no caller cap too, and no buffer is sized from a header (#1957 R2): a server's
    // announced length is untrusted, so the body grows as bytes arrive, up to the cap.
    let cap = body_cap(max);
    // Check for Content-Length
    if let Some(len) = headers
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<usize>().ok())
    {
        if len > cap {
            return Err(HttpError::BodyTooLarge(cap));
        }
        let mut buf = Vec::new();
        (&mut *reader).take(len as u64).read_to_end(&mut buf).await?;
        if buf.len() < len {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
        }
        return Ok(Bytes::from(buf));
    }

    // Check for chunked transfer encoding
    if let Some(te) = headers.get("transfer-encoding").and_then(|v| v.to_str().ok()) {
        if te.to_lowercase().contains("chunked") {
            return read_chunked_body(reader, Some(cap)).await;
        }
    }

    // Read until EOF
    let mut buf = Vec::new();
    (&mut *reader).take((cap as u64).saturating_add(1)).read_to_end(&mut buf).await?;
    if buf.len() > cap {
        return Err(HttpError::BodyTooLarge(cap));
    }
    Ok(Bytes::from(buf))
}

/// Takes a response's body as it arrives ([`Client::with_body_sink`]): for a download, which may be
/// larger than memory and slower than a page's timeout.
pub trait BodySink: Send + Sync {
    /// The head of a response that has a body and no `Content-Encoding`. True takes the body
    /// ([`Self::write`], and the [`Response`] has none); false leaves it to be kept as usual.
    fn begin(&self, url: &Url, status: StatusCode, headers: &HeaderMap) -> bool;
    /// The next bytes. An error ends the request with it.
    fn write(&self, chunk: &[u8]) -> std::io::Result<()>;
    /// A redirect to `to`, before it is asked. False ends the request with [`HttpError::RedirectRefused`].
    fn follows(&self, _to: &Url) -> bool {
        true
    }
}

struct SinkSlot {
    sink: Arc<dyn BodySink>,
    /// How often the sink was written to: a changed count is a transfer that has not stalled.
    wrote: AtomicU64,
    /// Where this hop's cookies go, until they are kept, and which it may set.
    jar: std::sync::Mutex<Option<(Arc<CookieJar>, SiteAccess)>>,
}

fn keep_cookies(jar: &CookieJar, url: &Url, headers: &HeaderMap, access: SiteAccess) {
    for value in headers.get_all(http::header::SET_COOKIE) {
        if let Ok(value) = value.to_str() {
            jar.set(url, value, CookieSource::Http, access);
        }
    }
}

impl SinkSlot {
    fn takes(&self, url: &Url, status: StatusCode, headers: &HeaderMap) -> bool {
        if headers.contains_key(http::header::CONTENT_ENCODING) {
            return false;
        }
        // Kept now and not after the body, which may be long, or never read to its end.
        if let Some((jar, access)) = self.jar().take() {
            keep_cookies(&jar, url, headers, access);
        }
        let takes = self.sink.begin(url, status, headers);
        if takes {
            // The sink may have waited for the user: that is no stall.
            self.wrote.fetch_add(1, Ordering::Relaxed);
        }
        takes
    }

    fn jar(&self) -> std::sync::MutexGuard<'_, Option<(Arc<CookieJar>, SiteAccess)>> {
        self.jar.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self, chunk: &[u8]) -> Result<(), HttpError> {
        self.wrote.fetch_add(1, Ordering::Relaxed);
        Ok(self.sink.write(chunk)?)
    }
}

/// [`read_body`] into a sink: the body's length. A body cut short is an error (a page shows what
/// arrived; a file with its end missing is not the file).
async fn sink_body<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    headers: &HeaderMap,
    slot: &SinkSlot,
) -> Result<u64, HttpError> {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let chunked = header("transfer-encoding").is_some_and(|te| te.to_ascii_lowercase().contains("chunked"));
    let mut total = 0;
    if !chunked {
        let length = header("content-length").and_then(|s| s.trim().parse::<u64>().ok());
        return copy_to_sink(reader, length, slot).await;
    }
    loop {
        let mut line = String::new();
        // A chunk-size line is short; a server that never ends one does not grow this buffer.
        if (&mut *reader).take(4096).read_line(&mut line).await? == 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
        }
        let size = u64::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| HttpError::InvalidResponse("Invalid chunk size".to_string()))?;
        if size == 0 {
            return Ok(total);
        }
        total += copy_to_sink(reader, Some(size), slot).await?;
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf).await?;
    }
}

/// Copy `length` bytes, or to the end of the stream, to the sink.
async fn copy_to_sink<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    length: Option<u64>,
    slot: &SinkSlot,
) -> Result<u64, HttpError> {
    let mut copied: u64 = 0;
    let mut buffer = vec![0u8; 64 * 1024];
    while length.is_none_or(|length| copied < length) {
        let room = length.map_or(buffer.len(), |length| (length - copied).min(buffer.len() as u64) as usize);
        let n = reader.read(&mut buffer[..room]).await?;
        if n == 0 {
            match length {
                Some(_) => return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into()),
                None => break,
            }
        }
        slot.write(&buffer[..n])?;
        copied += n as u64;
    }
    Ok(copied)
}

/// Read chunked transfer encoding body.
async fn read_chunked_body<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    max: Option<usize>,
) -> Result<Bytes, HttpError> {
    let max = body_cap(max);
    let mut body = Vec::new();

    loop {
        let mut size_line = String::new();
        let mut room = CHUNK_LINE_MAX;
        if read_head_line(reader, &mut size_line, &mut room).await.map_err(chunk_line_error)? == 0 {
            // The peer closed before the terminating 0-size chunk. Keep what
            // arrived, as Chrome does for a document: netflix.com's edge
            // intermittently closes at exactly 512 KiB of a ~660 KiB page,
            // and failing the whole navigation left a blank tab.
            warn!(received = body.len(), "chunked body truncated by EOF; using partial body");
            break;
        }

        // RFC 9112 §7.1.1: chunk-size may be followed by chunk extensions.
        let size_field = size_line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_field, 16)
            .map_err(|_| HttpError::InvalidResponse("Invalid chunk size".to_string()))?;

        if size == 0 {
            // Read trailing CRLF
            let mut _trailer = String::new();
            let mut room = CHUNK_LINE_MAX;
            let _ = read_head_line(reader, &mut _trailer, &mut room).await;
            break;
        }

        if body.len().saturating_add(size) > max {
            return Err(HttpError::BodyTooLarge(max));
        }
        // Not sized from the chunk-size line: it is the server's word, read as the bytes arrive.
        let mut chunk = Vec::new();
        (&mut *reader).take(size as u64).read_to_end(&mut chunk).await?;
        let complete = chunk.len() == size;
        body.extend_from_slice(&chunk);
        if !complete {
            warn!(received = body.len(), "chunked body truncated by EOF mid-chunk; using partial body");
            break;
        }

        // Read trailing CRLF after chunk
        let mut _crlf = [0u8; 2];
        let _ = reader.read_exact(&mut _crlf).await;
    }

    Ok(Bytes::from(body))
}

/// Streaming response for downloads.
pub struct StreamingResponse {
    /// HTTP status code.
    pub status: StatusCode,
    /// Response headers.
    pub headers: HeaderMap,
    /// Content length if known.
    pub content_length: Option<u64>,
    /// The underlying stream reader.
    reader: Box<dyn tokio::io::AsyncRead + Send + Unpin>,
}

impl StreamingResponse {
    /// Read a chunk of data.
    pub async fn chunk(&mut self, buf: &mut [u8]) -> Result<usize, HttpError> {
        use tokio::io::AsyncReadExt;
        let n = self.reader.read(buf).await?;
        Ok(n)
    }
}

/// Client extension for streaming downloads.
impl Client {
    /// Start a streaming GET request (for downloads).
    pub async fn get_streaming(&self, url: &str) -> Result<StreamingResponse, HttpError> {
        let parsed_url = Url::parse(url).map_err(|e| HttpError::InvalidUrl(e.to_string()))?;

        let scheme = parsed_url.scheme();
        let host = parsed_url
            .host_str()
            .ok_or_else(|| HttpError::InvalidUrl("Missing host".to_string()))?;
        let port = parsed_url.port_or_known_default().unwrap_or(if scheme == "https" {
            443
        } else {
            80
        });

        match scheme {
            "https" => self.streaming_https(host, port, &parsed_url).await,
            "http" => self.streaming_http(host, port, &parsed_url).await,
            _ => Err(HttpError::UnsupportedScheme(scheme.to_string())),
        }
    }

    async fn streaming_https(
        &self,
        host: &str,
        port: u16,
        url: &Url,
    ) -> Result<StreamingResponse, HttpError> {
        let addr = format!("{}:{}", host, port);
        let stream = self.connect(host, port).await?;

        // Streaming stays HTTP/1.1 in this PR: the streaming reader is a
        // BufRead line/chunk parser. When h2 is negotiated we buffer via the
        // h2 path and stream from memory — correct, just not incremental;
        // incremental h2 streaming is the follow-up.
        let (tls_stream, negotiated) = self.connect_tls(host, &addr, stream).await?;
        if negotiated == NegotiatedProtocol::H2 {
            return self.h2_download(tls_stream, url).await;
        }

        self.send_streaming_request(tls_stream, host, url).await
    }

    /// The h2 branch of a streaming download: buffered, and with no ceiling, as the HTTP/1.1 streaming path has
    /// none (a download may be any size). Page fetches keep [`DECODED_BODY_MAX`] (#1957 R1).
    async fn h2_download<S>(&self, stream: S, url: &Url) -> Result<StreamingResponse, HttpError>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let raw = self
            .clone()
            .with_max_body(usize::MAX)
            .send_request_h2(stream, &Method::GET, url, &HeaderMap::new(), &None)
            .await?;
        let len = raw.body.len() as u64;
        Ok(StreamingResponse {
            status: raw.status,
            headers: raw.headers,
            content_length: Some(len),
            reader: Box::new(std::io::Cursor::new(raw.body)),
        })
    }

    async fn streaming_http(
        &self,
        host: &str,
        port: u16,
        url: &Url,
    ) -> Result<StreamingResponse, HttpError> {
        let stream = self.connect(host, port).await?;

        self.send_streaming_request(stream, host, url).await
    }

    async fn send_streaming_request<S>(
        &self,
        mut stream: S,
        host: &str,
        url: &Url,
    ) -> Result<StreamingResponse, HttpError>
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        // Build and send request
        let path = if let Some(query) = url.query() {
            format!("{}?{}", url.path(), query)
        } else {
            url.path().to_string()
        };
        let path = if path.is_empty() { "/" } else { &path };

        // The same identity as every other request: UA, then its client
        // hints to a potentially trustworthy origin.
        let mut hints = String::new();
        if identity::sends_client_hints(url.scheme(), host) {
            for (name, value) in identity::client_hint_headers(&self.config.user_agent).into_iter().flatten() {
                hints.push_str(&format!("{name}: {value}\r\n"));
            }
        }
        let request = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\n{}Accept: */*\r\nConnection: close\r\n\r\n",
            path, host_and_port(url), self.config.user_agent, hints
        );

        stream.write_all(request.as_bytes()).await?;
        stream.flush().await?;

        // Read status and headers
        let mut reader = BufReader::new(stream);

        let mut room = HEAD_MAX;
        let mut status_line = String::new();
        read_head_line(&mut reader, &mut status_line, &mut room).await?;
        let (_, status) = parse_status_line(&status_line)?;

        let mut headers = HeaderMap::new();
        loop {
            let mut line = String::new();
            read_head_line(&mut reader, &mut line, &mut room).await?;
            let line = line.trim();
            if line.is_empty() {
                break;
            }

            if let Some((name, value)) = line.split_once(':') {
                if let (Ok(n), Ok(v)) = (
                    HeaderName::try_from(name.trim()),
                    HeaderValue::try_from(value.trim()),
                ) {
                    add_header(&mut headers, n, v)?;
                }
            }
        }

        let content_length = headers
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse().ok());

        Ok(StreamingResponse {
            status,
            headers,
            content_length,
            reader: Box::new(reader),
        })
    }
}

/// Blocking client for synchronous code (e.g., filter list downloads).
pub mod blocking {
    use super::*;

    /// Blocking HTTP client.
    pub struct Client {
        runtime: tokio::runtime::Runtime,
        inner: super::Client,
    }

    impl Client {
        /// Create a new blocking client with default config.
        pub fn new() -> Result<Self, HttpError> {
            Self::builder().build()
        }

        /// Create a client builder.
        pub fn builder() -> ClientBuilder {
            ClientBuilder {
                config: ClientConfig2::default(),
            }
        }

        /// Perform a blocking GET request.
        pub fn get(&self, url: &str) -> Result<Response, HttpError> {
            self.runtime.block_on(self.inner.get(url))
        }
    }

    /// Blocking client builder.
    pub struct ClientBuilder {
        config: ClientConfig2,
    }

    impl ClientBuilder {
        /// Set timeout.
        pub fn timeout(mut self, timeout: Duration) -> Self {
            self.config.timeout = timeout;
            self
        }

        /// Build the blocking client.
        pub fn build(self) -> Result<Client, HttpError> {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| HttpError::IoError(io::Error::other(e)))?;

            let inner = super::Client::with_config(self.config)?;

            Ok(Client { runtime, inner })
        }
    }
}

tokio::task_local! {
    /// Where [`Client::send_once`] learns the status before the body is read.
    static ANSWERED: Arc<std::sync::OnceLock<StatusCode>>;
}

/// The final response's headers are there.
fn answered(status: StatusCode) {
    let _ = ANSWERED.try_with(|answer| answer.set(status));
}

/// How a request was answered: status (`failed` if no headers came), method, host and path, and
/// whether the body did not arrive whole. No query, user name or header. A path can still hold
/// something private: look before passing such a log on. What [`Client::get_streaming`] fetches is
/// not listed. `RUST_LOG=off,rustkit_http::answers=debug` logs these lines alone.
fn answer_line(method: &Method, url: &Url, status: Option<StatusCode>, whole: bool) -> String {
    let answer = status.map_or("failed".to_string(), |s| s.as_u16().to_string());
    let body = if status.is_some() && !whole { " (body incomplete)" } else { "" };
    format!("{answer} {method} {}{}{body}", url.host_str().unwrap_or(""), url.path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_line_has_no_query_or_user_name() {
        let url = Url::parse("https://me:secret@www.example.com:8443/a/b?token=1#x").unwrap();
        let forbidden = Some(StatusCode::FORBIDDEN);
        assert_eq!(answer_line(&Method::POST, &url, forbidden, true), "403 POST www.example.com/a/b");
        assert_eq!(answer_line(&Method::GET, &url, forbidden, false), "403 GET www.example.com/a/b (body incomplete)");
        assert_eq!(answer_line(&Method::GET, &url, None, false), "failed GET www.example.com/a/b");
    }

    use std::io::Read as _;

    /// A server that never ends its headers, or one header, fails at the limit.
    #[test]
    fn a_response_head_without_an_end_is_refused_at_the_limit() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for unit in ["X-A: b\r\n", "b"] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = stream.read(&mut [0u8; 2048]);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nX-Long: ");
                // 8 MiB, or until the client hangs up.
                let block = unit.repeat(65_536 / unit.len());
                (0..128).take_while(|_| stream.write_all(block.as_bytes()).is_ok()).count()
            });
            let client = Client::new().unwrap();
            let got = rt.block_on(client.get(&format!("http://127.0.0.1:{port}/")));
            assert!(matches!(got, Err(HttpError::HeadersTooLarge(HEAD_MAX))), "{:?}", got.map(|r| r.status));
            assert!(server.join().unwrap() < 128, "the client stopped reading");
        }
    }

    /// What the client makes of one response with this head and the body `ok`.
    fn answer_to(head: String) -> Result<Response, HttpError> {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0u8; 2048]);
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(b"ok");
        });
        let got = rt.block_on(Client::new().unwrap().get(&format!("http://127.0.0.1:{port}/")));
        server.join().unwrap();
        got
    }

    /// The limit is on all of the head, its last blank line included, as in Chrome 148.
    #[test]
    fn a_response_head_is_read_up_to_the_limit_and_no_further() {
        let head = |size: usize| {
            let start = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nX-Long: ";
            format!("{start}{}\r\n\r\n", "b".repeat(size - start.len() - 4))
        };
        assert_eq!(head(HEAD_MAX).len(), HEAD_MAX);
        let read = answer_to(head(HEAD_MAX)).unwrap();
        assert_eq!((read.status.as_u16(), &read.body[..]), (200, &b"ok"[..]));
        let over = answer_to(head(HEAD_MAX + 1));
        assert!(matches!(over, Err(HttpError::HeadersTooLarge(_))), "{:?}", over.map(|r| r.status));
    }

    /// A head under the size limit with more header names than are kept is too large as well.
    #[test]
    fn a_response_head_with_too_many_header_names_is_refused() {
        let digit = |n: usize| char::from(b"abcdefghijklmnopqrstuvwxyz0123456789"[n % 36]);
        let names: String = (0..25_000).map(|n| format!("{}{}{}:\r\n", digit(n), digit(n / 36), digit(n / 1296))).collect();
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n{names}\r\n");
        assert!(head.len() < HEAD_MAX);
        let got = answer_to(head);
        assert!(matches!(got, Err(HttpError::HeadersTooLarge(_))), "{:?}", got.map(|r| r.status));
    }

    /// The profile's UA travels with its client hints, right after it, and a
    /// caller's own copies of either never reach the wire: the header and
    /// the hints cannot disagree (docs/NETWORK_IDENTITY.md).
    #[test]
    fn h2_request_headers_carry_the_profile_client_hints() {
        let ua = rustkit_common::identity::user_agent();
        let mut headers = HeaderMap::new();
        headers.insert("user-agent", HeaderValue::from_static("Spoof/1.0"));
        headers.insert("sec-ch-ua", HeaderValue::from_static("\"Spoof\";v=\"1\""));
        let pairs = h2_request_headers(ua, &headers);
        let names: Vec<&str> = pairs.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(&names[..4], &["user-agent", "sec-ch-ua", "sec-ch-ua-mobile", "sec-ch-ua-platform"]);
        assert_eq!(pairs[0].1.to_str().unwrap(), ua);
        assert_eq!(pairs[1].1.to_str().unwrap(), rustkit_common::identity::sec_ch_ua());
        assert_eq!(pairs[2].1.to_str().unwrap(), "?0");
        assert_eq!(names.iter().filter(|n| **n == "sec-ch-ua").count(), 1);
        assert_eq!(names.iter().filter(|n| **n == "user-agent").count(), 1);

        // Any other UA (a test tool's) sends no hints at all.
        let pairs = h2_request_headers("HiWave/test", &HeaderMap::new());
        assert!(pairs.iter().all(|(n, _)| !n.as_str().starts_with("sec-ch-ua")));
    }

    #[test]
    fn h2_request_headers_strip_connection_specific_fields() {
        // RFC 9113 §8.1.2: these are illegal on h2. Before the extract they
        // lived only inside `send_request_h2`, so a regression could only be
        // caught by a live h2 negotiation.
        let mut headers = HeaderMap::new();
        headers.insert("connection", HeaderValue::from_static("keep-alive"));
        headers.insert("keep-alive", HeaderValue::from_static("timeout=5"));
        headers.insert("proxy-connection", HeaderValue::from_static("close"));
        headers.insert("transfer-encoding", HeaderValue::from_static("chunked"));
        headers.insert("upgrade", HeaderValue::from_static("h2c"));
        headers.insert("host", HeaderValue::from_static("evil.example"));
        headers.insert("x-custom", HeaderValue::from_static("ok"));
        headers.insert("referer", HeaderValue::from_static("https://doc.example/p"));

        let pairs = h2_request_headers("HiWave/test", &headers);
        let names: Vec<&str> = pairs.iter().map(|(n, _)| n.as_str()).collect();

        for illegal in [
            "connection",
            "keep-alive",
            "proxy-connection",
            "transfer-encoding",
            "upgrade",
            "host",
        ] {
            assert!(
                !names.contains(&illegal),
                "{illegal} must not appear on an h2 request: {names:?}"
            );
            assert!(is_h2_illegal_request_header(illegal));
        }

        assert_eq!(names[0], "user-agent");
        assert_eq!(pairs[0].1.to_str().unwrap(), "HiWave/test");
        assert!(names.contains(&"referer"));
        assert!(names.contains(&"x-custom"));
        assert!(names.contains(&"accept-encoding"));
        assert!(!is_h2_illegal_request_header("referer"));
        assert!(!is_h2_illegal_request_header("x-custom"));
    }

    /// #707: before this, `cookie_store(true)` was a no-op and
    /// `document.cookie` / `Set-Cookie` stayed inert.
    #[test]
    fn cookie_store_true_installs_a_jar_and_false_leaves_none() {
        let with = ClientBuilder::new()
            .cookie_store(true)
            .build()
            .expect("client with jar");
        assert!(with.cookie_jar().is_some(), "cookie_store(true) must install a jar");

        let without = ClientBuilder::new()
            .cookie_store(false)
            .build()
            .expect("client without jar");
        assert!(
            without.cookie_jar().is_none(),
            "cookie_store(false) must leave the client jar-less"
        );

        let default = ClientBuilder::new().build().expect("default client");
        assert!(
            default.cookie_jar().is_none(),
            "the builder default is off until cookie_store(true)"
        );
    }

    #[test]
    fn multiple_set_cookie_response_headers_are_all_preserved_and_stored() {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\n\
                     Set-Cookie: first=1; Max-Age=3600; Path=/\r\n\
                     Set-Cookie: second=2; Path=/\r\n\
                     Set-Cookie: third=3; HttpOnly; Path=/\r\n\
                     Content-Length: 2\r\n\
                     Connection: close\r\n\r\nok"
                );
            }
        });

        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let url = Url::parse(&format!("http://127.0.0.1:{port}/login")).unwrap();
        let client = ClientBuilder::new().cookie_store(true).build().expect("client");

        // Regular HTTP/1.1 response: all three Set-Cookie headers preserved and stored in jar.
        let hooks = RedirectHooks { site: CookieSite::User, ..RedirectHooks::default() };
        let resp = rt.block_on(client.request_with_hooks(Method::GET, url.as_str(), HeaderMap::new(), None, hooks)).expect("get");
        let set_cookies: Vec<&str> = resp
            .headers
            .get_all(http::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect();
        assert_eq!(set_cookies.len(), 3, "all Set-Cookie headers must be preserved: {set_cookies:?}");
        let jar = client.cookie_jar().expect("jar");
        assert_eq!(
            jar.header_for(&url, false, SiteAccess::SameSite).as_deref(),
            Some("first=1; second=2; third=3")
        );

        // Streaming HTTP/1.1 response: all three Set-Cookie headers preserved.
        let stream_resp = rt.block_on(client.get_streaming(url.as_str())).expect("streaming");
        let stream_cookies: Vec<&str> = stream_resp
            .headers
            .get_all(http::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect();
        assert_eq!(stream_cookies.len(), 3, "streaming must preserve all Set-Cookie headers: {stream_cookies:?}");
    }

    #[test]
    fn test_parse_status_line() {
        let (version, status) = parse_status_line("HTTP/1.1 200 OK\r\n").unwrap();
        assert_eq!(version, Version::HTTP_11);
        assert_eq!(status, StatusCode::OK);

        let (version, status) = parse_status_line("HTTP/1.0 404 Not Found").unwrap();
        assert_eq!(version, Version::HTTP_10);
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[test]
    fn an_empty_platform_root_load_is_not_cached_for_the_life_of_the_process() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let loads = Arc::new(AtomicUsize::new(0));
        let cell = RootsCell::default();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        // A hold of zero: the failure is not kept at all, so the next load asks again.
        assert!(rt.block_on(cell.get(counting(&loads, false), Duration::ZERO)).is_err(), "an empty load is an error");
        let got = rt.block_on(cell.get(counting(&loads, true), Duration::ZERO));
        assert!(got.is_ok(), "a later successful load must be used, not the earlier empty one");
        // The failing call asked the platform ROOT_LOAD_ATTEMPTS times (NET-LAZY-TLS).
        assert_eq!(loads.load(Ordering::SeqCst), ROOT_LOAD_ATTEMPTS + 1);
        assert!(rt.block_on(cell.get(counting(&loads, false), Duration::ZERO)).is_ok());
        assert_eq!(loads.load(Ordering::SeqCst), ROOT_LOAD_ATTEMPTS + 1, "a good store is cached and not reloaded");
    }

    /// A load that counts itself and finds one anchor (`usable`) or none.
    fn counting(loads: &Arc<std::sync::atomic::AtomicUsize>, usable: bool) -> RootsLoad {
        let loads = loads.clone();
        Arc::new(move || {
            loads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            (if usable { one_anchor() } else { RootStore::empty() }, String::new())
        })
    }

    fn one_anchor() -> RootStore {
        use tokio_rustls::rustls::pki_types::{Der, TrustAnchor};
        RootStore {
            roots: vec![TrustAnchor {
                subject: Der::from_slice(b"subject"),
                subject_public_key_info: Der::from_slice(b"spki"),
                name_constraints: None,
            }],
        }
    }

    #[test]
    fn an_empty_platform_root_error_says_why() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let load: RootsLoad = Arc::new(|| (RootStore::empty(), "2 load errors, first: keychain busy".to_string()));
        let err = rt.block_on(RootsCell::default().get(load, ROOT_LOAD_FAILURE_HOLD)).unwrap_err().to_string();
        assert!(err.contains("keychain busy"), "the platform's reason must reach the caller: {err}");
        assert!(err.contains("no usable platform root certificates"), "{err}");
    }

    /// NET-LAZY-TLS: a client is built without the platform roots: a `data:`, `blob:`, `file:`
    /// or `about:` load (and plain http) never needs them, and on macOS the keychain read they
    /// take fails now and then (batch 119: 2 of 7 rustkit-net runs, "no usable platform root
    /// certificates (... failed to load user trust settings: I/O error)").
    #[test]
    fn a_client_is_built_without_loading_the_platform_roots() {
        let probe = fail_platform_roots_on_this_thread("failed to load user trust settings: I/O error");
        let built = Client::new();
        assert!(built.is_ok(), "the client is built: {:?}", built.err().map(|e| e.to_string()));
        assert_eq!(probe.loads(), 0, "building a client loads no roots");
    }

    /// A local TCP listener that accepts and holds `n` connections (no TLS spoken): enough for a
    /// client to reach its TLS setup.
    fn silent_listener(n: usize) -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for stream in listener.incoming().take(n) {
                held.push(stream);
            }
            std::thread::sleep(Duration::from_secs(5));
        });
        port
    }

    /// NET-LAZY-TLS: the first https request loads the roots; a failed load is the request's
    /// error and says why. It is remembered for a moment (R1: K connections must not each pay
    /// the retries), so a request right after fails at once without loading, and one after
    /// that moment loads again.
    #[test]
    fn the_first_https_request_loads_the_roots_and_a_failure_is_not_kept() {
        let probe = fail_platform_roots_on_this_thread("keychain busy");
        let client = Client::new().expect("a client");
        assert_eq!(probe.loads(), 0);
        let port = silent_listener(3);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let url = format!("https://127.0.0.1:{port}/");
        let err = rt.block_on(client.get(&url)).err().expect("no roots, no handshake").to_string();
        assert!(err.contains("no usable platform root certificates") && err.contains("keychain busy"), "{err}");
        let first = probe.loads();
        assert!(first >= 1, "the https request loaded the roots");
        let err = rt.block_on(client.get(&url)).err().expect("still no roots").to_string();
        assert!(err.contains("keychain busy"), "the remembered failure says why: {err}");
        assert_eq!(probe.loads(), first, "a failure just seen is not loaded again at once");
        std::thread::sleep(ROOT_LOAD_FAILURE_HOLD + Duration::from_millis(100));
        let _ = rt.block_on(client.get(&url));
        assert!(probe.loads() > first, "after a moment, a failed load is tried again");
    }

    /// NET-LAZY-TLS (R1 on #1413): K concurrent https requests on one current-thread runtime (the
    /// content thread's) with the platform roots failing neither stop the runtime nor each pay
    /// the retries: the load runs off the thread, once, and the others share its answer.
    #[test]
    fn concurrent_https_requests_with_failing_roots_do_not_stall_the_runtime() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        const K: usize = 8;
        let probe = fail_platform_roots_on_this_thread("keychain busy");
        let client = Client::new().expect("a client");
        let port = silent_listener(K);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let ticks = Arc::new(AtomicUsize::new(0));
        let (elapsed, failed) = rt.block_on(async {
            let ticker = {
                let ticks = ticks.clone();
                tokio::spawn(async move {
                    loop {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                        ticks.fetch_add(1, Ordering::SeqCst);
                    }
                })
            };
            let started = std::time::Instant::now();
            let url = format!("https://127.0.0.1:{port}/");
            let gets: Vec<_> = (0..K)
                .map(|_| {
                    let (client, url) = (client.clone(), url.clone());
                    tokio::spawn(async move { client.get(&url).await.is_err() })
                })
                .collect();
            let mut failed = 0;
            for get in gets {
                failed += usize::from(get.await.unwrap());
            }
            ticker.abort();
            (started.elapsed(), failed)
        });
        assert_eq!(failed, K, "no roots, no handshake");
        println!("{K} requests took {elapsed:?}");
        assert!(ticks.load(Ordering::SeqCst) >= 5, "the runtime kept running other tasks ({} ticks)", ticks.load(Ordering::SeqCst));
        // Counted, not timed: each request paying the retries in turn is K times the loads.
        assert_eq!(probe.loads(), ROOT_LOAD_ATTEMPTS, "one load, its tries, for all {K} requests");
    }

    /// NET-LAZY-TLS: one load tries the platform again before it fails (the keychain read flakes
    /// once in a while), and a store that loaded is kept for the process.
    #[test]
    fn a_failed_root_load_is_tried_again_before_it_fails() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let loads = Arc::new(AtomicUsize::new(0));
        let counted = loads.clone();
        let load: RootsLoad = Arc::new(move || {
            if counted.fetch_add(1, Ordering::SeqCst) + 1 < 3 {
                return (RootStore::empty(), "keychain busy".to_string());
            }
            (one_anchor(), String::new())
        });
        let cell = RootsCell::default();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let got = rt.block_on(cell.get(load, ROOT_LOAD_FAILURE_HOLD));
        assert!(got.is_ok(), "the third try loads: {:?}", got.err().map(|e| e.to_string()));
        assert_eq!(loads.load(Ordering::SeqCst), 3);
        let kept: RootsLoad = Arc::new(|| unreachable!("kept"));
        assert!(rt.block_on(cell.get(kept, ROOT_LOAD_FAILURE_HOLD)).is_ok());
    }

    #[test]
    fn test_client_builder() {
        let client = Client::builder()
            .user_agent("TestAgent/1.0")
            .timeout(Duration::from_secs(10))
            .redirect(true, 5)
            .build()
            .unwrap();

        assert_eq!(client.config.user_agent, "TestAgent/1.0");
        assert_eq!(client.config.timeout, Duration::from_secs(10));
        assert_eq!(client.config.max_redirects, 5);
    }

    #[test]
    fn test_response_helpers() {
        let mut headers = HeaderMap::new();
        headers.insert("content-type", HeaderValue::from_static("text/html"));
        headers.insert("content-length", HeaderValue::from_static("1234"));

        let response = Response {
            status: StatusCode::OK,
            version: Version::HTTP_11,
            headers,
            body: Bytes::from("Hello"),
            url: Url::parse("https://example.com").unwrap(),
            encoded_body_size: 5,
            redirect_chain: Vec::new(),
            redirect_headers: Vec::new(),
        };

        assert!(response.is_success());
        assert_eq!(response.content_type(), Some("text/html"));
        assert_eq!(response.content_length(), Some(1234));
        assert_eq!(response.text().unwrap(), "Hello");
    }

    fn decode_chunked(raw: &[u8]) -> Result<Bytes, HttpError> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut reader = BufReader::new(raw);
        rt.block_on(read_chunked_body(&mut reader, None))
    }

    #[test]
    fn chunked_body_decodes_extensions_and_terminator() {
        let body = decode_chunked(b"5;name=val\r\nhello\r\n6\r\n world\r\n0\r\n\r\n").unwrap();
        assert_eq!(&body[..], b"hello world");
    }

    #[test]
    fn chunked_body_truncated_by_eof_keeps_what_arrived() {
        // EOF where the next size line should be (netflix.com's edge closes
        // at 512 KiB), and EOF inside a chunk: both used to fail the whole
        // navigation with "Invalid chunk size" / UnexpectedEof.
        let at_boundary = decode_chunked(b"5\r\nhello\r\n").unwrap();
        assert_eq!(&at_boundary[..], b"hello");
        let mid_chunk = decode_chunked(b"5\r\nhello\r\na\r\n wor").unwrap();
        assert_eq!(&mid_chunk[..], b"hello wor");
    }

    #[test]
    fn chunked_body_rejects_a_garbage_size_line() {
        assert!(matches!(
            decode_chunked(b"zz\r\nhello\r\n0\r\n\r\n"),
            Err(HttpError::InvalidResponse(_))
        ));
    }

    /// GZIP-FIRST-MEMBER: Chrome 148.0.7778.216 decodes only the first gzip member and ignores whatever follows
    /// it (docs/diagnostics/2026-12-16/accept-encoding/later_frame_probe.mjs, later_frame.json: two valid members,
    /// a second with a wrong CRC, bytes that are not a member, or a second cut off all give the first member's
    /// 3607 bytes, never an error). A body must not become more, or fail, because of what comes after.
    #[test]
    fn gzip_decodes_the_first_member_only_as_chrome_does() {
        let first = b"<p>first frame </p>".repeat(200);
        let second = gzip(&b"<p>second frame </p>".repeat(200));
        let mut bad_crc = second.clone();
        let at = bad_crc.len() - 5;
        bad_crc[at] ^= 0xff;
        let cut = second[..second.len() / 2].to_vec();
        for (what, tail) in [("a valid second member", second.clone()), ("a second member with a wrong CRC", bad_crc),
                             ("bytes that are not a member", b"not a member, just bytes".to_vec()), ("a second member cut off", cut)] {
            let mut headers = HeaderMap::new();
            headers.insert("content-encoding", HeaderValue::from_static("gzip"));
            let body = [gzip(&first), tail].concat();
            let got = decode_content_encoding(Bytes::from(body), &mut headers);
            assert_eq!(got.as_deref().ok(), Some(&first[..]), "{what}");
        }
    }

    pub(super) fn gzip(data: &[u8]) -> Vec<u8> {
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut enc, data).unwrap();
        enc.finish().unwrap()
    }

    /// HTTP/1.1 to a potentially trustworthy origin (loopback) sends the
    /// profile's UA once, with its client hints; a caller's `User-Agent`
    /// is not sent beside it.
    #[test]
    fn http1_sends_the_profile_ua_and_client_hints_once() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => request.extend_from_slice(&buf[..n]),
                }
            }
            tx.send(String::from_utf8_lossy(&request).to_string()).unwrap();
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").unwrap();
        });
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let client = Client::builder().build().unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("user-agent", HeaderValue::from_static("Spoof/1.0"));
        rt.block_on(client.request(Method::GET, &format!("http://127.0.0.1:{port}/"), headers, None))
            .unwrap();
        let request = rx.recv().unwrap();
        let lower = request.to_ascii_lowercase();
        let ua = rustkit_common::identity::user_agent();
        assert!(request.contains(&format!("\r\nUser-Agent: {ua}\r\n")), "{request}");
        assert_eq!(lower.matches("\r\nuser-agent:").count(), 1, "{request}");
        assert!(request.contains(&format!("\r\nsec-ch-ua: {}\r\n", rustkit_common::identity::sec_ch_ua())), "{request}");
        assert!(request.contains("\r\nsec-ch-ua-mobile: ?0\r\n"), "{request}");
        assert!(lower.contains("\r\nsec-ch-ua-platform: \""), "{request}");
    }

    /// R2 on #1936: like Chrome 148, no `Sec-Fetch-*` to a URL that is not potentially trustworthy
    /// (plain http to anything but loopback), whether the caller set them (rustkit-net's metadata, or a
    /// redirect hop from https) or the transport would default them. Other headers still go.
    #[test]
    fn no_fetch_metadata_to_a_url_that_is_not_potentially_trustworthy() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let client = Client::builder().build().unwrap();
        let sent = |headers: HeaderMap, url: &str| -> String {
            let url = Url::parse(url).unwrap();
            rt.block_on(async {
                let (near, mut far) = tokio::io::duplex(1 << 16);
                let server = tokio::spawn(async move {
                    let mut got = Vec::new();
                    let mut buf = [0u8; 4096];
                    while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                        let n = far.read(&mut buf).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        got.extend_from_slice(&buf[..n]);
                    }
                    far.write_all(b"HTTP/1.1 204 No Content\r\n\r\n").await.unwrap();
                    String::from_utf8_lossy(&got).to_ascii_lowercase()
                });
                let host = url.host_str().unwrap().to_string();
                let _ = client.send_request(near, &host, &Method::GET, &url, &headers, &None).await;
                server.await.unwrap()
            })
        };
        let mut sub = HeaderMap::new();
        for (n, v) in [("accept", "*/*"), ("sec-fetch-dest", "script"), ("sec-fetch-mode", "no-cors"), ("sec-fetch-site", "cross-site")] {
            sub.insert(HeaderName::from_static(n), HeaderValue::from_static(v));
        }
        for headers in [sub.clone(), HeaderMap::new()] {
            let plain = sent(headers.clone(), "http://example.test/a.js");
            assert!(!plain.contains("\r\nsec-fetch-"), "{plain}");
            assert!(plain.contains("\r\naccept: "), "{plain}");
            let loopback = sent(headers, "http://127.0.0.1:9/a.js");
            assert!(loopback.contains("\r\nsec-fetch-dest: "), "{loopback}");
        }
    }

    #[test]
    fn requests_gzip_and_decodes_it() {
        // Serves gzip only to a client that asks for it, as real sites do;
        // anything else gets the page a bot gets.
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => request.extend_from_slice(&buf[..n]),
                }
            }
            let request = String::from_utf8_lossy(&request).to_ascii_lowercase();
            if request.contains("\r\naccept-encoding: gzip") {
                let body = gzip(b"<p>the real page</p>");
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(&body).unwrap();
            } else {
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\n\r\nautomated bot")
                    .unwrap();
            }
        });

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let client = Client::builder().build().unwrap();
        let response = rt
            .block_on(client.request(
                Method::GET,
                &format!("http://127.0.0.1:{port}/"),
                HeaderMap::new(),
                None,
            ))
            .unwrap();
        assert_eq!(response.text().unwrap(), "<p>the real page</p>");
        assert!(response.headers.get("content-encoding").is_none());
        assert!(response.headers.get("content-length").is_none());
    }

    #[test]
    fn requests_chunked_gzip_and_decodes_after_reassembling_chunks() {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => request.extend_from_slice(&buf[..n]),
                }
            }

            let body = gzip(b"<p>chunked and compressed</p>");
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\
                      Content-Encoding: gzip\r\n\r\n",
                )
                .unwrap();
            for chunk in body.chunks(7) {
                write!(stream, "{:x};part=test\r\n", chunk.len()).unwrap();
                stream.write_all(chunk).unwrap();
                stream.write_all(b"\r\n").unwrap();
            }
            stream.write_all(b"0\r\n\r\n").unwrap();
        });

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let client = Client::builder().build().unwrap();
        let response = rt
            .block_on(client.request(
                Method::GET,
                &format!("http://127.0.0.1:{port}/"),
                HeaderMap::new(),
                None,
            ))
            .unwrap();

        server.join().unwrap();
        assert_eq!(response.text().unwrap(), "<p>chunked and compressed</p>");
        assert!(response.headers.get("content-encoding").is_none());
    }

    #[test]
    fn content_encoding_decodes_deflate_both_ways_and_keeps_a_truncated_prefix() {
        let decode = |encoding: &str, body: Vec<u8>| {
            let mut headers = HeaderMap::new();
            headers.insert("content-encoding", HeaderValue::from_str(encoding).unwrap());
            decode_content_encoding(Bytes::from(body), &mut headers)
        };
        let text = b"hello hello hello hello world".repeat(50);

        let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut zlib, &text).unwrap();
        assert_eq!(&decode("deflate", zlib.finish().unwrap()).unwrap()[..], &text[..]);

        let mut raw = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut raw, &text).unwrap();
        assert_eq!(&decode("deflate", raw.finish().unwrap()).unwrap()[..], &text[..]);

        let big: Vec<u8> = (0..200_000u32).flat_map(|i| i.to_le_bytes()).collect();
        let mut cut = gzip(&big);
        cut.truncate(cut.len() / 2);
        let partial = decode("gzip", cut).unwrap();
        assert!(!partial.is_empty() && big.starts_with(&partial));

        // Cannot be undone here: left alone. (zstd could until ACCEPT-ENCODING 4b decoded it; a body that is
        // not zstd is an error now, see `content_encoding_decodes_zstd`.)
        assert_eq!(&decode("compress", b"xyz".to_vec()).unwrap()[..], b"xyz");
        assert!(decode("gzip", b"not gzip".to_vec()).is_err());
    }

    /// ACCEPT-ENCODING 4b: "hello zstd hello zstd hello zstd world\n" x 40 (1560 bytes), zstd level 19 with
    /// a content checksum (python-zstandard 0.19 / libzstd), and a second frame, "second frame\n".
    const ZSTD_HELLO: [u8; 41] = [
        0x28, 0xb5, 0x2f, 0xfd, 0x64, 0x18, 0x05, 0xdd, 0x00, 0x00, 0x88, 0x68, 0x65, 0x6c, 0x6c, 0x6f, 0x20, 0x7a,
        0x73, 0x74, 0x64, 0x20, 0x77, 0x6f, 0x72, 0x6c, 0x64, 0x0a, 0x02, 0x00, 0xee, 0x29, 0xf5, 0x17, 0x2b, 0xc5,
        0x0b, 0x0f, 0xbd, 0xf4, 0x71,
    ];
    const ZSTD_SECOND: [u8; 22] = [
        0x28, 0xb5, 0x2f, 0xfd, 0x20, 0x0d, 0x69, 0x00, 0x00, 0x73, 0x65, 0x63, 0x6f, 0x6e, 0x64, 0x20, 0x66, 0x72,
        0x61, 0x6d, 0x65, 0x0a,
    ];
    /// "x" x 100 in a frame with no content size, so its window descriptor (byte 5) stands alone.
    fn zstd_x100_with_window(descriptor: u8) -> Vec<u8> {
        vec![0x28, 0xb5, 0x2f, 0xfd, 0x00, descriptor, 0x45, 0x00, 0x00, 0x10, 0x78, 0x78, 0x01, 0x00, 0x3f, 0x01, 0x2c]
    }

    fn zstd(body: Vec<u8>, max: Option<usize>) -> Result<Bytes, HttpError> {
        let mut headers = HeaderMap::new();
        headers.insert("content-encoding", HeaderValue::from_static("zstd"));
        decode_content_encoding_capped(Bytes::from(body), &mut headers, max)
    }

    /// #1944 R1: a later zstd frame that fails. Chrome 148.0.7778.216 (docs/diagnostics/2026-12-16/
    /// accept-encoding/later_frame_probe.mjs, later_frame.json): a second frame with a wrong checksum, or bytes
    /// that are not a frame, fail the whole response (ERR_CONTENT_DECODING_FAILED); a second frame cut off keeps
    /// the first frame's output (3607 of 3607 bytes) and nothing of the cut one.
    #[test]
    fn a_later_zstd_frame_that_is_corrupt_fails_the_body_and_one_cut_off_keeps_the_earlier_frames() {
        let text = b"hello zstd hello zstd hello zstd world\n".repeat(40);
        let not_a_frame = [ZSTD_HELLO.to_vec(), b"not a frame at all, just bytes".to_vec()].concat();
        assert!(matches!(zstd(not_a_frame, None), Err(HttpError::InvalidResponse(_))));
        // Byte 6 of the second frame is its block header: block type 3 is reserved (RFC 8878 §3.1.1.2.2).
        let mut reserved = ZSTD_SECOND.to_vec();
        reserved[6] = (13 << 3) | (3 << 1) | 1;
        let corrupt = [ZSTD_HELLO.to_vec(), reserved].concat();
        assert!(matches!(zstd(corrupt, None), Err(HttpError::InvalidResponse(_))));
        let mut bad_sum = ZSTD_HELLO.to_vec();
        let last = bad_sum.len() - 1;
        bad_sum[last] ^= 0xff;
        assert!(matches!(zstd([ZSTD_HELLO.to_vec(), bad_sum].concat(), None), Err(HttpError::InvalidResponse(_))));
        let cut = [ZSTD_HELLO.to_vec(), ZSTD_HELLO[..20].to_vec()].concat();
        assert_eq!(&zstd(cut, None).unwrap()[..], &text[..]);
    }

    /// ACCEPT-ENCODING 4b: a zstd body is decoded (RFC 8878), frames one after another included; the window
    /// is limited to 8 MiB (RFC 9659 §3: a client may refuse more, and Chrome does); the decoded size is
    /// capped like gzip's and brotli's; a body that is not zstd is an error. Chrome 148 asks for it.
    #[test]
    fn content_encoding_decodes_zstd() {
        let text = b"hello zstd hello zstd hello zstd world\n".repeat(40);
        assert_eq!(&zstd(ZSTD_HELLO.to_vec(), None).unwrap()[..], &text[..]);
        let both = [ZSTD_HELLO.to_vec(), ZSTD_SECOND.to_vec()].concat();
        assert_eq!(&zstd(both, None).unwrap()[..], &[&text[..], b"second frame\n"].concat()[..]);

        // Window 8 MiB (descriptor 0x68): decoded. 16 MiB (0x70): refused, before any allocation.
        assert_eq!(&zstd(zstd_x100_with_window(0x68), None).unwrap()[..], &[b'x'; 100][..]);
        assert!(zstd(zstd_x100_with_window(0x70), None).is_err());

        assert!(matches!(zstd(ZSTD_HELLO.to_vec(), Some(1000)), Err(HttpError::BodyTooLarge(1000))));
        assert!(zstd(vec![0xff; 16], None).is_err());
        assert!(zstd(ZSTD_HELLO[..12].to_vec(), None).is_err());

        // And we ask for it, with Chrome 148's exact string.
        assert_eq!(ACCEPT_ENCODING, "gzip, deflate, br, zstd");
    }

    /// `"checksummed zstd body, as Chrome verifies it"`, as Node 25's `zlib.zstdCompressSync` encodes it
    /// with `ZSTD_c_checksumFlag` on (descriptor 0x24): the last four bytes are the content checksum.
    const ZSTD_CHECKSUMMED: [u8; 57] = [
        0x28, 0xb5, 0x2f, 0xfd, 0x24, 0x2c, 0x61, 0x01, 0x00, 0x63, 0x68, 0x65, 0x63, 0x6b, 0x73, 0x75, 0x6d,
        0x6d, 0x65, 0x64, 0x20, 0x7a, 0x73, 0x74, 0x64, 0x20, 0x62, 0x6f, 0x64, 0x79, 0x2c, 0x20, 0x61, 0x73,
        0x20, 0x43, 0x68, 0x72, 0x6f, 0x6d, 0x65, 0x20, 0x76, 0x65, 0x72, 0x69, 0x66, 0x69, 0x65, 0x73, 0x20,
        0x69, 0x74, 0xbd, 0x2b, 0x73, 0x11,
    ];

    /// Chrome 148 verifies the zstd content checksum (libzstd's default): a wrong one fails the resource
    /// (net::ERR_CONTENT_DECODING_FAILED, nothing shown), while a frame cut off before its checksum bytes
    /// shows what decoded (docs/diagnostics/2026-12-16/accept-encoding/chrome-148-zstd-checksum.json).
    /// Run by `cargo test -p rustkit-http --lib content_encoding`.
    #[test]
    fn content_encoding_zstd_checksum_is_verified_like_chrome() {
        let text = b"checksummed zstd body, as Chrome verifies it";
        assert_eq!(&zstd(ZSTD_CHECKSUMMED.to_vec(), None).unwrap()[..], &text[..]);
        let mut bad = ZSTD_CHECKSUMMED.to_vec();
        *bad.last_mut().unwrap() ^= 0xff;
        match zstd(bad, None) {
            Err(HttpError::InvalidResponse(m)) => assert!(m.contains("checksum"), "{m}"),
            other => panic!("a wrong checksum must fail the body, got {other:?}"),
        }
        // Cut off before the checksum: what decoded is kept, as for the other codings and as Chrome does.
        let cut = ZSTD_CHECKSUMMED[..ZSTD_CHECKSUMMED.len() - 4].to_vec();
        assert_eq!(&zstd(cut, None).unwrap()[..], &text[..]);
        let half = ZSTD_CHECKSUMMED[..ZSTD_CHECKSUMMED.len() - 2].to_vec();
        assert_eq!(&zstd(half, None).unwrap()[..], &text[..]);
        // Cut inside the block: still an error with nothing decoded (as before), and the cap still holds.
        assert!(zstd(ZSTD_CHECKSUMMED[..20].to_vec(), None).is_err());
        assert!(matches!(zstd(ZSTD_CHECKSUMMED[..53].to_vec(), Some(10)), Err(HttpError::BodyTooLarge(10))));
    }

    /// `"hello hello hello hello world"` fifty times (1450 bytes), as Node's
    /// `zlib.brotliCompressSync` encodes it.
    const BROTLI_HELLO: [u8; 26] = [
        0x1b, 0xa9, 0x05, 0xe0, 0x8c, 0x94, 0x6e, 0xde, 0x44, 0x55, 0x86, 0x96, 0x6c, 0x20, 0x6f,
        0x39, 0xc8, 0x3c, 0x86, 0xd5, 0x81, 0x13, 0xe2, 0x88, 0x8f, 0x1a,
    ];

    /// 49 MiB of `a`, as Node's `zlib.brotliCompressSync` (quality 11) encodes
    /// it: 92 bytes. A decompression bomb past the test cap.
    const BROTLI_49MIB: [u8; 92] = [
        0xcb, 0xff, 0xff, 0x3f, 0xf8, 0x25, 0xc2, 0xe2, 0xb1, 0x40, 0x20, 0xf7, 0xfe, 0x8f, 0xff,
        0xff, 0x7f, 0xf0, 0x4b, 0x00, 0xc4, 0x61, 0x11, 0x80, 0xee, 0xfd, 0x1f, 0xff, 0xff, 0xff,
        0xe0, 0x97, 0x00, 0x88, 0xc3, 0x02, 0x00, 0xdd, 0xfb, 0x3f, 0xfe, 0xff, 0xff, 0xc1, 0x2f,
        0x01, 0x10, 0x87, 0x05, 0x00, 0xba, 0xf7, 0x7f, 0xfc, 0xff, 0xff, 0x83, 0x5f, 0x02, 0x20,
        0x0e, 0x0b, 0x00, 0x74, 0xef, 0xff, 0xf8, 0xff, 0xff, 0x07, 0xbf, 0x04, 0x40, 0x1c, 0x16,
        0x00, 0xe8, 0xde, 0xff, 0xd5, 0xff, 0xff, 0xe3, 0x97, 0x00, 0x88, 0xc3, 0x02, 0x00, 0xdd,
        0xfb, 0x07,
    ];

    /// DECODE-CAP-ALWAYS: decoding with no caller cap (a plain fetch) still
    /// stops at the default ceiling (under `cfg(test)` 48 MiB) with a clean
    /// error, for every coding.
    fn decode_uncapped(encoding: &'static str, body: Vec<u8>) -> Result<Bytes, HttpError> {
        let mut headers = HeaderMap::new();
        headers.insert("content-encoding", HeaderValue::from_static(encoding));
        decode_content_encoding(Bytes::from(body), &mut headers)
    }

    fn over_cap() -> Vec<u8> {
        vec![b'a'; 49 << 20]
    }

    #[test]
    fn the_default_decoded_cap_is_512_mib_and_applies_with_no_caller_cap() {
        assert_eq!(DECODED_BODY_MAX, 512 * 1024 * 1024);
        let r = decode_uncapped("gzip", gzip(&over_cap()));
        assert!(matches!(r, Err(HttpError::BodyTooLarge(n)) if n == DEFAULT_DECODED_CAP));
        // A body under the cap decodes whole.
        assert_eq!(decode_uncapped("gzip", gzip(&[b'a'; 1 << 20])).unwrap().len(), 1 << 20);
    }

    /// #1957 R2 nit: a caller cap of `usize::MAX` must not overflow the `cap + 1` read limit
    /// (a debug-build panic before).
    #[test]
    fn a_caller_cap_of_usize_max_does_not_overflow_the_read_limit() {
        let mut headers = HeaderMap::new();
        headers.insert("content-encoding", HeaderValue::from_static("gzip"));
        let r = decode_content_encoding_capped(Bytes::from(gzip(b"hello")), &mut headers, Some(usize::MAX));
        assert_eq!(&r.unwrap()[..], b"hello");
    }

    #[test]
    fn a_gzip_bomb_stops_at_the_default_cap_with_no_caller_cap() {
        let r = decode_uncapped("gzip", gzip(&over_cap()));
        assert!(matches!(r, Err(HttpError::BodyTooLarge(_))), "{:?}", r.map(|b| b.len()));
    }

    #[test]
    fn a_deflate_bomb_stops_at_the_default_cap_with_no_caller_cap() {
        use std::io::Write;
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&over_cap()).unwrap();
        let r = decode_uncapped("deflate", z.finish().unwrap());
        assert!(matches!(r, Err(HttpError::BodyTooLarge(_))), "zlib: {:?}", r.map(|b| b.len()));
        let mut raw = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        raw.write_all(&over_cap()).unwrap();
        let r = decode_uncapped("deflate", raw.finish().unwrap());
        assert!(matches!(r, Err(HttpError::BodyTooLarge(_))), "raw: {:?}", r.map(|b| b.len()));
    }

    #[test]
    fn a_brotli_bomb_stops_at_the_default_cap_with_no_caller_cap() {
        let r = decode_uncapped("br", BROTLI_49MIB.to_vec());
        assert!(matches!(r, Err(HttpError::BodyTooLarge(_))), "{:?}", r.map(|b| b.len()));
    }

    /// Some servers send `Content-Encoding: br` to a client that did not ask
    /// for it (seen on web fonts in a hand test); the body must still reach
    /// the caller as the resource's bytes.
    #[test]
    fn content_encoding_decodes_brotli_sent_unasked() {
        let text = b"hello hello hello hello world".repeat(50);

        let mut headers = HeaderMap::new();
        headers.insert("content-encoding", HeaderValue::from_static("br"));
        headers.insert("content-length", HeaderValue::from_static("26"));
        let decoded = decode_content_encoding(Bytes::from(BROTLI_HELLO.to_vec()), &mut headers).unwrap();
        assert_eq!(&decoded[..], &text[..]);
        assert!(headers.get("content-encoding").is_none());
        assert!(headers.get("content-length").is_none());

        // The size cap holds for brotli as for gzip: 26 bytes must not become
        // more than the caller allows.
        let mut headers = HeaderMap::new();
        headers.insert("content-encoding", HeaderValue::from_static("br"));
        let capped = decode_content_encoding_capped(Bytes::from(BROTLI_HELLO.to_vec()), &mut headers, Some(1000));
        assert!(matches!(capped, Err(HttpError::BodyTooLarge(1000))));

        // A body that is not brotli is an error, as for gzip, and so is one
        // cut off before anything decoded.
        let decode = |body: Vec<u8>| {
            let mut headers = HeaderMap::new();
            headers.insert("content-encoding", HeaderValue::from_static("br"));
            decode_content_encoding(Bytes::from(body), &mut headers)
        };
        assert!(decode(vec![0xff; 16]).is_err());
        assert!(decode(BROTLI_HELLO[..20].to_vec()).is_err());

        // We ask for it (ACCEPT-ENCODING 4a; the whole string is checked in `content_encoding_decodes_zstd`).
        assert!(ACCEPT_ENCODING.split(", ").any(|c| c == "br"));
    }

    /// The same over a socket: the request carries Chrome 148's Accept-Encoding,
    /// the server answers in brotli, the caller gets the text.
    #[test]
    fn a_brotli_response_to_a_request_that_did_not_ask_is_decoded() {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => request.extend_from_slice(&buf[..n]),
                }
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Encoding: br\r\nContent-Length: 26\r\n\r\n")
                .unwrap();
            stream.write_all(&BROTLI_HELLO).unwrap();
            String::from_utf8_lossy(&request).to_ascii_lowercase()
        });

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let client = Client::builder().build().unwrap();
        let response = rt
            .block_on(client.request(
                Method::GET,
                &format!("http://127.0.0.1:{port}/"),
                HeaderMap::new(),
                None,
            ))
            .unwrap();

        let request = server.join().unwrap();
        assert!(request.contains("\r\naccept-encoding: gzip, deflate, br, zstd\r\n"), "{request}");
        assert_eq!(response.text().unwrap(), "hello hello hello hello world".repeat(50));
        assert!(response.headers.get("content-encoding").is_none());
    }

    /// Chrome 148 offers br and zstd only to a potentially trustworthy URL (https, or loopback over plain
    /// http), and `gzip, deflate` to any other plain-http one: middleboxes on plain http mangle them
    /// (docs/diagnostics/2026-12-16/accept-encoding/chrome-148-accept-encoding-scheme.json). Run by
    /// `cargo test -p rustkit-http --lib accept_encoding`.
    #[test]
    fn accept_encoding_offers_br_and_zstd_only_to_potentially_trustworthy_urls() {
        use std::io::{Read, Write};

        struct ToLoopback;
        impl Resolve for ToLoopback {
            fn resolve<'a>(&'a self, _host: &'a str, port: u16) -> ResolveFuture<'a> {
                Box::pin(async move { Ok(vec![std::net::SocketAddr::from(([127, 0, 0, 1], port))]) })
            }
        }
        let sent = |host: &str| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").unwrap();
                String::from_utf8_lossy(&request).to_ascii_lowercase()
            });
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            let client = Client::builder().build().unwrap().with_resolver(Arc::new(ToLoopback));
            rt.block_on(client.request(Method::GET, &format!("http://{host}:{port}/"), HeaderMap::new(), None))
                .unwrap();
            let request = server.join().unwrap();
            request
                .lines()
                .find_map(|l| l.strip_prefix("accept-encoding: "))
                .unwrap_or("")
                .trim()
                .to_string()
        };
        assert_eq!(sent("probe.test"), "gzip, deflate");
        assert_eq!(sent("127.0.0.1"), "gzip, deflate, br, zstd");
        assert_eq!(sent("localhost"), "gzip, deflate, br, zstd");
    }

    #[test]
    fn test_default_config() {
        let config = ClientConfig2::default();
        // The one network identity (docs/NETWORK_IDENTITY.md), never a
        // Safari claim.
        assert_eq!(config.user_agent, rustkit_common::identity::user_agent());
        assert!(!config.user_agent.contains("Version/17"));
        assert!(!config.user_agent.contains("605.1.15"));
        assert_eq!(config.timeout, Duration::from_secs(30));
        assert_eq!(config.max_redirects, 10);
        assert!(config.follow_redirects);
    }
}


#[cfg(test)]
mod governed_tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Serve `reply` to each connection until the listener is dropped; count accepts.
    async fn serve(reply: Vec<u8>) -> (u16, Arc<std::sync::atomic::AtomicUsize>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let h = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                h.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let reply = reply.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = s.read(&mut buf).await;
                    let _ = s.write_all(&reply).await;
                    let _ = s.shutdown().await;
                });
            }
        });
        (port, hits)
    }

    fn client() -> Client {
        Client::new().unwrap()
    }

    /// An answer whose body breaks off, is too large or never ends is still an answer.
    #[tokio::test]
    async fn the_status_is_known_even_if_the_body_fails() {
        let once = |client: Client, port: u16| async move {
            let url = Url::parse(&format!("http://127.0.0.1:{port}/a")).unwrap();
            let (status, response) = client.send_once("127.0.0.1", port, &Method::GET, &url, &HeaderMap::new(), &None).await;
            (status.map(|s| s.as_u16()), response.map(|r| r.status.as_u16()).map_err(|e| e.to_string()))
        };
        let answer = |head: &str| format!("HTTP/1.1 {head}\r\n\r\nhi").into_bytes();

        let (port, _) = serve(answer("200 OK\r\nContent-Length: 2")).await;
        assert_eq!(once(client(), port).await, (Some(200), Ok(200)));
        let (port, _) = serve(answer("403 Forbidden\r\nContent-Length: 9")).await;
        let (status, response) = once(client(), port).await;
        assert!(status == Some(403) && response.is_err(), "broke off: {status:?} {response:?}");
        let (status, response) = once(client().with_max_body(4), port).await;
        assert!(status == Some(403) && response.as_ref().is_err_and(|e| e.contains("exceeds")), "too large: {status:?} {response:?}");
        let (port, _) = serve(Vec::new()).await;
        let (status, response) = once(client(), port).await;
        assert!(status.is_none() && response.is_err(), "no answer: {status:?} {response:?}");

        // The headers, then silence.
        let held = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = held.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = held.accept().await.unwrap();
            let _ = s.read(&mut [0u8; 2048]).await;
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhi").await;
            std::future::pending::<()>().await;
        });
        let short = ClientBuilder::new().timeout(Duration::from_millis(500)).build().unwrap();
        let (status, response) = once(short, port).await;
        assert!(status == Some(200) && response.as_ref().is_err_and(|e| e.contains("timeout")), "timed out: {status:?} {response:?}");
    }

    #[tokio::test]
    async fn a_public_only_client_never_connects_to_loopback_on_any_site() {
        let (port, hits) = serve(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi".to_vec()).await;
        let c = client().with_address_policy(AddressPolicy::PublicOnly);
        for url in [
            format!("http://127.0.0.1:{port}/"),
            format!("http://localhost:{port}/"),
            format!("http://[::1]:{port}/"),
        ] {
            let r = c.get(&url).await;
            assert!(matches!(r, Err(HttpError::AddressDenied(_))), "{url}: {r:?}");
            let r = c.get_streaming(&url).await;
            assert!(matches!(r, Err(HttpError::AddressDenied(_))), "streaming {url}");
        }
        // https goes through the same connect: refused before the handshake.
        let r = c.get(&format!("https://127.0.0.1:{port}/")).await;
        assert!(matches!(r, Err(HttpError::AddressDenied(_))), "https: {r:?}");
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0, "a socket was opened");
    }

    #[tokio::test]
    async fn the_default_client_still_reaches_loopback() {
        let (port, hits) = serve(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi".to_vec()).await;
        let r = client().get(&format!("http://127.0.0.1:{port}/")).await.unwrap();
        assert_eq!(r.text().unwrap(), "hi");
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn without_following_a_redirect_comes_back_as_the_response() {
        let (target_port, target_hits) = serve(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi".to_vec()).await;
        let reply = format!(
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{target_port}/x\r\nContent-Length: 0\r\n\r\n"
        );
        let (port, _) = serve(reply.into_bytes()).await;
        let r = client()
            .with_follow_redirects(false)
            .get(&format!("http://127.0.0.1:{port}/"))
            .await
            .unwrap();
        assert_eq!(r.status.as_u16(), 302);
        assert_eq!(r.header("location"), Some(&format!("http://127.0.0.1:{target_port}/x")[..]));
        assert_eq!(target_hits.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_followed_redirect_chain_and_the_encoded_size_are_kept() {
        let body = super::tests::gzip(b"<p>the real page</p>");
        let mut reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        reply.extend_from_slice(&body);
        let (target_port, _) = serve(reply).await;
        let hop = format!(
            "HTTP/1.1 301 Moved Permanently\r\nLocation: http://127.0.0.1:{target_port}/end\r\nContent-Length: 0\r\n\r\n"
        );
        let (hop_port, _) = serve(hop.into_bytes()).await;
        let first = format!(
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{hop_port}/hop\r\nContent-Length: 0\r\n\r\n"
        );
        let (port, _) = serve(first.into_bytes()).await;
        let r = client().get(&format!("http://127.0.0.1:{port}/start")).await.unwrap();
        assert_eq!(r.text().unwrap(), "<p>the real page</p>");
        assert_eq!(r.encoded_body_size, body.len() as u64);
        let chain: Vec<(String, u16)> = r
            .redirect_chain
            .iter()
            .map(|(url, status)| (url.to_string(), status.as_u16()))
            .collect();
        assert_eq!(
            chain,
            vec![
                (format!("http://127.0.0.1:{port}/start"), 302),
                (format!("http://127.0.0.1:{hop_port}/hop"), 301),
            ]
        );
        assert_eq!(r.url.as_str(), format!("http://127.0.0.1:{target_port}/end"));
    }

    #[tokio::test]
    async fn a_body_cap_refuses_content_length_chunked_eof_and_gzip_bombs() {
        let small = client().with_max_body(10);
        let cl = format!("HTTP/1.1 200 OK\r\nContent-Length: 20\r\n\r\n{}", "x".repeat(20));
        let (p, _) = serve(cl.into_bytes()).await;
        let r = small.get(&format!("http://127.0.0.1:{p}/")).await;
        assert!(matches!(r, Err(HttpError::BodyTooLarge(10))), "content-length: {r:?}");

        let chunked = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{}\r\n0\r\n\r\n",
            20,
            "x".repeat(20)
        );
        let (p, _) = serve(chunked.into_bytes()).await;
        let r = small.get(&format!("http://127.0.0.1:{p}/")).await;
        assert!(matches!(r, Err(HttpError::BodyTooLarge(10))), "chunked: {r:?}");

        let eof = format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{}", "x".repeat(20));
        let (p, _) = serve(eof.into_bytes()).await;
        let r = small.get(&format!("http://127.0.0.1:{p}/")).await;
        assert!(matches!(r, Err(HttpError::BodyTooLarge(10))), "eof: {r:?}");

        // 1 MiB of zeros gzips to about a kilobyte: small on the wire, large decoded.
        use flate2::write::GzEncoder;
        let mut enc = GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(&vec![0u8; 1 << 20]).unwrap();
        let gz = enc.finish().unwrap();
        let mut reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
            gz.len()
        )
        .into_bytes();
        reply.extend_from_slice(&gz);
        let (p, _) = serve(reply).await;
        let r = small.get(&format!("http://127.0.0.1:{p}/")).await;
        assert!(matches!(r, Err(HttpError::BodyTooLarge(10))), "gzip bomb: {r:?}");

        // #1957 R2 nit: a cap of usize::MAX reads to EOF without overflowing the `cap + 1` limit.
        let eof = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nhello";
        let (p, _) = serve(eof.as_bytes().to_vec()).await;
        let r = client().with_max_body(usize::MAX).get(&format!("http://127.0.0.1:{p}/")).await.unwrap();
        assert_eq!(r.text().unwrap(), "hello");

        // Under the cap is untouched.
        let ok = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";
        let (p, _) = serve(ok.as_bytes().to_vec()).await;
        let r = small.get(&format!("http://127.0.0.1:{p}/")).await.unwrap();
        assert_eq!(r.text().unwrap(), "hello");
    }

    /// DECODE-CAP-ALWAYS R2 (#1957): with no caller cap, the raw body is capped too, and no buffer is sized from a
    /// header before any bytes arrive. A server announcing a huge Content-Length or chunk size gets an error; the
    /// process lives (before, `vec![0u8; len]` / `Vec::with_capacity(size)` aborted it on the allocation).
    #[tokio::test]
    async fn a_huge_announced_length_is_an_error_not_an_allocation_with_no_caller_cap() {
        let plain = client();
        let cl = "HTTP/1.1 200 OK\r\nContent-Length: 99999999999999\r\n\r\nhi";
        let (p, _) = serve(cl.as_bytes().to_vec()).await;
        let r = plain.get(&format!("http://127.0.0.1:{p}/")).await;
        assert!(matches!(r, Err(HttpError::BodyTooLarge(_))), "content-length: {:?}", r.map(|x| x.body.len()));

        let chunked = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nFFFFFFFFFFFF\r\nhi";
        let (p, _) = serve(chunked.as_bytes().to_vec()).await;
        let r = plain.get(&format!("http://127.0.0.1:{p}/")).await;
        assert!(matches!(r, Err(HttpError::BodyTooLarge(_))), "chunked: {:?}", r.map(|x| x.body.len()));

        // Read to EOF: past the default cap (48 MiB under cfg(test)) is an error, not an unbounded buffer.
        let mut eof = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec();
        eof.extend_from_slice(&vec![b'x'; 49 << 20]);
        let (p, _) = serve(eof).await;
        let r = plain.get(&format!("http://127.0.0.1:{p}/")).await;
        assert!(matches!(r, Err(HttpError::BodyTooLarge(_))), "eof: {:?}", r.map(|x| x.body.len()));
    }
}

/// H2-WINDOW-SIZE: the h2 client's advertised flow-control windows, checked from
/// the server side of a loopback h2 connection (prior-knowledge h2 over plain TCP,
/// straight into `send_request_h2`). No wall-clock assertions: the timeouts below
/// are hang guards only.
#[cfg(test)]
mod h2_window_tests {
    use super::*;
    use std::future::poll_fn;
    use tokio::net::{TcpListener, TcpStream};

    const TWO_MB: usize = 2 * 1024 * 1024;

    /// One h2 connection on a loopback listener. For the single request it
    /// reserves `body_len` of send capacity and reports the capacity the client
    /// granted BEFORE any byte of body is sent (so before the client could
    /// release anything), then sends the body in capacity-sized pieces.
    async fn serve_h2_once(
        body_len: usize,
    ) -> (u16, tokio::sync::oneshot::Receiver<usize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (granted_tx, granted_rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            // The server's own send buffer (h2 default 400 KiB) would cap the
            // capacity it can report; lift it so only the client's windows limit.
            let mut conn = h2::server::Builder::new()
                .max_send_buffer_size(4 * TWO_MB)
                .handshake::<_, Bytes>(sock)
                .await
                .unwrap();
            let mut granted_tx = Some(granted_tx);
            while let Some(req) = conn.accept().await {
                let (_req, mut respond) = req.unwrap();
                let granted_tx = granted_tx.take();
                tokio::spawn(async move {
                    let response = http::Response::builder().status(200).body(()).unwrap();
                    let mut send = respond.send_response(response, false).unwrap();

                    // Capacity the client's windows allow without any release:
                    // min(stream window, connection window, body_len). Wait for it
                    // to stop growing (the connection WINDOW_UPDATE may trail the
                    // request HEADERS); a stall at the default 65,535 ends the wait.
                    send.reserve_capacity(body_len.min(TWO_MB));
                    loop {
                        if send.capacity() >= body_len.min(TWO_MB) {
                            break;
                        }
                        let grew = tokio::time::timeout(
                            Duration::from_secs(2),
                            poll_fn(|cx| send.poll_capacity(cx)),
                        )
                        .await;
                        if !matches!(grew, Ok(Some(Ok(_)))) {
                            break;
                        }
                    }
                    if let Some(tx) = granted_tx {
                        let _ = tx.send(send.capacity());
                    }

                    // Send the whole body, only as fast as the client's window
                    // allows: completes only if the client releases capacity.
                    let mut left = body_len;
                    while left > 0 {
                        send.reserve_capacity(left);
                        let cap = match send.capacity() {
                            0 => match poll_fn(|cx| send.poll_capacity(cx)).await {
                                Some(Ok(n)) => n,
                                _ => return,
                            },
                            n => n,
                        };
                        let n = cap.min(left);
                        send.send_data(Bytes::from(vec![b'x'; n]), n == left).unwrap();
                        left -= n;
                    }
                });
            }
        });
        (port, granted_rx)
    }

    /// #1957 R1 (Prometheus): a download over h2 has no ceiling (it may be any size), while a page fetch over
    /// h2 keeps the default one. `get_streaming`'s h2 branch is `h2_download`; it needs TLS ALPN to be
    /// reached from `get_streaming`, so the branch is driven here over plain TCP.
    #[tokio::test]
    async fn an_h2_download_over_the_default_cap_completes_and_a_page_fetch_does_not() {
        let len = DEFAULT_DECODED_CAP + (1 << 20);
        let (port, _) = serve_h2_once(len).await;
        let client = Client::new().unwrap();
        let url = Url::parse(&format!("http://127.0.0.1:{port}/big")).unwrap();
        let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let mut download = tokio::time::timeout(Duration::from_secs(120), client.h2_download(tcp, &url))
            .await
            .expect("h2 download hung")
            .expect("a download over the page cap completes");
        let mut body = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut download.reader, &mut body).await.unwrap();
        assert_eq!(body.len(), len);

        let (port, _) = serve_h2_once(len).await;
        let url = Url::parse(&format!("http://127.0.0.1:{port}/big")).unwrap();
        let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let page = client.send_request_h2(tcp, &Method::GET, &url, &HeaderMap::new(), &None).await;
        assert!(matches!(page, Err(HttpError::BodyTooLarge(_))), "a page fetch keeps the cap: {:?}", page.map(|r| r.body.len()));
    }

    /// One h2 response whose header list is `size` bytes, counted as RFC 9113 6.5.2 does (name, value
    /// and 32 for each field, `:status` included).
    async fn fetch_head(size: usize) -> Result<RawResponse, HttpError> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let mut conn = h2::server::handshake(sock).await.unwrap();
            while let Some(Ok((_req, mut respond))) = conn.accept().await {
                let value = "a".repeat(size - (7 + 3 + 32) - (3 + 32));
                let response = http::Response::builder().status(200).header("x-b", value).body(()).unwrap();
                let _ = respond.send_response(response, true);
            }
        });
        let client = Client::new().unwrap();
        let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
        let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        tokio::time::timeout(
            Duration::from_secs(60),
            client.send_request_h2(tcp, &Method::GET, &url, &HeaderMap::new(), &None),
        )
        .await
        .expect("h2 fetch hung")
    }

    /// The h2 crate takes a list below the limit and refuses one that reaches it.
    #[tokio::test]
    async fn an_h2_response_head_at_the_limit_is_refused() {
        assert_eq!(fetch_head(HEAD_MAX - 1).await.unwrap().status, 200);
        for size in [HEAD_MAX, HEAD_MAX + 1] {
            assert!(fetch_head(size).await.is_err(), "{size}");
        }
    }

    /// `h2_response_error` knows a list far over the limit by the h2 crate's own text for it. This
    /// fails if an update of the crate changes that text.
    #[tokio::test]
    async fn an_h2_response_head_far_over_the_limit_has_its_own_error() {
        let got = fetch_head(HEAD_MAX * 5).await;
        assert!(matches!(got, Err(HttpError::HeadersTooLarge(HEAD_MAX))), "{:?}", got.map(|r| r.status));
    }

    async fn fetch(port: u16) -> RawResponse {
        let client = Client::new().unwrap();
        let url = Url::parse(&format!("http://127.0.0.1:{port}/big")).unwrap();
        let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        tokio::time::timeout(
            Duration::from_secs(120),
            client.send_request_h2(tcp, &Method::GET, &url, &HeaderMap::new(), &None),
        )
        .await
        .expect("h2 fetch hung (capacity never released?)")
        .unwrap()
    }

    /// A DATA frame on stream 1, as bytes.
    fn data_frame(payload: &[u8], end: bool) -> Vec<u8> {
        let len = (payload.len() as u32).to_be_bytes();
        [&len[1..], &[0, u8::from(end), 0, 0, 0, 1], payload].concat()
    }

    /// Answers the one request with status 200 and `frames`, in one write: the h2 crate's own server
    /// would pace them. Then waits for the client to hang up.
    async fn serve_raw_h2_once(frames: Vec<u8>) -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let (mut read, mut write) = sock.into_split();
            // The preface, then frames until the request's HEADERS (type 1).
            read.read_exact(&mut [0u8; 24]).await.unwrap();
            loop {
                let mut head = [0u8; 9];
                read.read_exact(&mut head).await.unwrap();
                let len = u32::from_be_bytes([0, head[0], head[1], head[2]]) as usize;
                read.read_exact(&mut vec![0u8; len]).await.unwrap();
                if head[3] == 1 {
                    break;
                }
            }
            // SETTINGS, SETTINGS ack, and HEADERS (END_HEADERS) with `:status: 200`.
            let mut out = vec![0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 4, 1, 0, 0, 0, 0, 0, 0, 1, 1, 4, 0, 0, 0, 1, 0x88];
            out.extend(frames);
            let _ = write.write_all(&out).await;
            let _ = read.read_to_end(&mut Vec::new()).await;
        });
        port
    }

    async fn try_fetch(port: u16) -> Result<RawResponse, HttpError> {
        let client = Client::new().unwrap();
        let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
        let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        tokio::time::timeout(
            Duration::from_secs(60),
            client.send_request_h2(tcp, &Method::GET, &url, &HeaderMap::new(), &None),
        )
        .await
        .expect("h2 fetch hung")
    }

    /// A server that flushes often sends many small DATA frames, and they can arrive all at once.
    #[tokio::test]
    async fn a_burst_of_tiny_data_frames_loads() {
        let count = 800;
        let mut frames: Vec<u8> = (0..count).flat_map(|_| data_frame(b"0123456789", false)).collect();
        frames.extend(data_frame(b"", true));
        let port = serve_raw_h2_once(frames).await;
        let raw = try_fetch(port).await.expect("a legitimate response loads");
        assert_eq!(raw.body.len(), count * 10);
    }

    /// Frames that carry nothing and never end the response are a flood: the connection is closed.
    #[tokio::test]
    async fn a_flood_of_empty_data_frames_is_cut_off() {
        let port = serve_raw_h2_once(data_frame(b"", false).repeat(200_000)).await;
        let got = try_fetch(port).await;
        assert!(matches!(got, Err(HttpError::InvalidResponse(_))), "{:?}", got.map(|r| r.body.len()));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_client_grants_a_2mb_body_in_one_window() {
        // Default h2 windows are 65,535 bytes per stream and per connection:
        // a 2 MB body then needs ~32 WINDOW_UPDATE round trips. The client
        // must advertise enough window that the server can send all of it
        // before the client hands any capacity back.
        let (port, granted) = serve_h2_once(TWO_MB).await;
        let raw = fetch(port).await;
        assert_eq!(raw.body.len(), TWO_MB);
        let granted = granted.await.unwrap();
        assert!(
            granted >= TWO_MB,
            "client granted only {granted} bytes up front; a 2 MB body needs one window, not {} round trips",
            TWO_MB.div_ceil(granted.max(1))
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_body_far_larger_than_the_window_still_completes() {
        // 40 MB is larger than both windows, so this only finishes if the
        // client keeps releasing capacity as chunks arrive.
        let len = 40 * 1024 * 1024;
        let (port, _granted) = serve_h2_once(len).await;
        let raw = fetch(port).await;
        assert_eq!(raw.body.len(), len);
        assert_eq!(raw.encoded_len, len as u64);
        assert!(raw.body.iter().all(|&b| b == b'x'));
    }
}

#[cfg(test)]
mod handshake_error_tests {
    use super::*;

    #[test]
    fn a_certificate_for_another_name_is_reported_without_the_names() {
        use tokio_rustls::rustls::{CertificateError, Error};
        let failed = |why| handshake_error(std::io::Error::new(std::io::ErrorKind::InvalidData, Error::InvalidCertificate(why)));
        let e = failed(CertificateError::NotValidForNameContext {
            expected: ServerName::try_from("intranet").unwrap(),
            presented: vec!["payroll".into(), "files.example.com".into()],
        });
        assert_eq!(e.to_string(), "TLS error: the certificate is for another name");
        assert!(!format!("{e:?}").contains("intranet") && !format!("{e:?}").contains("payroll"));
        assert!(failed(CertificateError::UnknownIssuer).to_string().contains("UnknownIssuer"));
    }
}
