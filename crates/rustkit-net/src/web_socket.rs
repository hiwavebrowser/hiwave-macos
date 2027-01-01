//! WebSocket for a page: which connections its [`FetchPolicy`] lets it open, and the connection itself
//! (`rustkit_http::websocket`) with the loader's cookies, resolver and shield.
//!
//! A socket is held to what a fetch() is: mixed content, the address rules of
//! [`crate::policy`], the shield (as `$websocket`), the page's request budget, and cookies to the
//! page's own origin only, as `SameSite` lets them. A WebSocket has no CORS: the server judges the `Origin` it is sent.
//! `connect-src` is enforced here for sockets, as Chrome 148 matches it
//! (docs/diagnostics/2026-12-21/websocket_cft148.json); fetch() and XHR do not enforce the page's CSP yet.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use rustkit_http::websocket::{http_url, line, Budget, Handshake, Opened};
pub use rustkit_http::websocket::{Command, Handle, Incoming};
use rustkit_http::{AddressPolicy, CookieSite};
use tokio::sync::Semaphore;
use url::Url;

use crate::policy::{Denial, FetchPolicy};
use crate::{mixed_content, InterceptAction, MixedContent, NetError, Request, RequestDestination, ResourceLoader};

/// Sockets one page may have at once, connecting ones included. Each holds a file descriptor of the
/// process. Chrome's limit is 255.
const MAX_SOCKETS_PER_PAGE: usize = 64;
/// Sockets all pages of the process may have at once, unless a quarter of its open files is fewer: they
/// must leave room for the files and connections of everything else.
const MAX_SOCKETS: usize = 256;
/// What all of a page's sockets may have received and script not yet heard.
const MAX_RECEIVED_PER_PAGE: usize = 256 * 1024 * 1024;
/// From the lookup to the server's answer (Chrome's limit).
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(240);

#[derive(Debug, Clone)]
pub struct WebSocketRequest {
    /// `ws:` or `wss:`, no fragment.
    pub url: Url,
    pub protocols: Vec<String>,
    /// What the policies of the page's `<meta>`s say when it asks, beside those the page began with.
    pub metas: ConnectSrc,
}

/// A page's sockets, as its policy counts them.
pub(crate) struct PageSockets {
    slots: Arc<Semaphore>,
    /// The places of all pages ([`all_slots`]).
    all: Arc<Semaphore>,
    received: Arc<Budget>,
}

impl Default for PageSockets {
    fn default() -> Self {
        PageSockets {
            slots: Arc::new(Semaphore::new(MAX_SOCKETS_PER_PAGE)),
            all: all_slots().clone(),
            received: Budget::new(MAX_RECEIVED_PER_PAGE),
        }
    }
}

impl PageSockets {
    /// A place for one more socket, on its page and in the process, held until it is dropped.
    fn place(&self) -> Option<[tokio::sync::OwnedSemaphorePermit; 2]> {
        Some([self.slots.clone().try_acquire_owned().ok()?, self.all.clone().try_acquire_owned().ok()?])
    }
}

/// The process's places, counted from the open-file limit at the first page: the app has raised it by then.
fn all_slots() -> &'static Arc<Semaphore> {
    static ALL: std::sync::LazyLock<Arc<Semaphore>> =
        std::sync::LazyLock::new(|| Arc::new(Semaphore::new(places_within(crate::open_file_limit()))));
    &ALL
}

fn places_within(open_files: Option<u64>) -> usize {
    open_files.map_or(MAX_SOCKETS, |n| usize::try_from(n / 4).unwrap_or(MAX_SOCKETS).min(MAX_SOCKETS))
}

/// The `connect-src` of every policy a page came with (`default-src` where a policy has none).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ConnectSrc {
    sources: Vec<Vec<String>>,
    /// The policies of the page's response, whole: [`FetchPolicy::response_policies`].
    response: Vec<String>,
}

impl ConnectSrc {
    /// `policies`: the values of the page's `Content-Security-Policy` headers and `<meta>`s.
    pub fn new<'a>(policies: impl IntoIterator<Item = &'a str>) -> Self {
        let lists = policies.into_iter().flat_map(|header| header.split(',')).filter_map(|policy| {
            let find = |name: &str| {
                policy.split(';').find_map(|directive| {
                    let mut words = directive.split_ascii_whitespace();
                    // Chrome drops a directive with any other character in it.
                    words.next().filter(|n| directive.is_ascii() && n.eq_ignore_ascii_case(name))?;
                    Some(words.map(lowercase_except_path).collect::<Vec<_>>())
                })
            };
            find("connect-src").or_else(|| find("default-src"))
        });
        ConnectSrc { sources: lists.collect(), response: Vec::new() }
    }

    /// Keeps the values of the page's `Content-Security-Policy` headers, for what else asks them.
    pub fn of_response(mut self, headers: &[String]) -> Self {
        self.response = headers.to_vec();
        self
    }

    /// Whether each policy has a source that matches `url` (`ws:` or `wss:`), for a page at `page`.
    pub fn allows(&self, page: &Url, url: &Url) -> bool {
        self.sources.iter().all(|sources| sources.iter().any(|source| matches_socket(source, page, url)))
    }
}

/// A source's scheme and host are compared in lower case; its path is not.
fn lowercase_except_path(source: &str) -> String {
    let after_scheme = source.find("://").map_or(0, |i| i + 3);
    let path = source[after_scheme..].find('/').map_or(source.len(), |i| after_scheme + i);
    format!("{}{}", source[..path].to_ascii_lowercase(), &source[path..])
}

fn matches_socket(source: &str, page: &Url, url: &Url) -> bool {
    // `ws` sources allow the secure scheme too; `http` and `https` ones, and hosts named without a
    // scheme on an http(s) page, match no socket at all in Chrome 148.
    let scheme_ok = |scheme: &str| scheme == url.scheme() || (scheme == "ws" && url.scheme() == "wss");
    if source == "*" {
        return true;
    }
    if source == "'self'" {
        let same_scheme = match page.scheme() {
            "https" => url.scheme() == "wss",
            "http" => true,
            _ => false,
        };
        let upgraded = page.port_or_known_default() == Some(80) && url.port_or_known_default() == Some(443);
        return same_scheme && page.host() == url.host() && (page.port_or_known_default() == url.port_or_known_default() || upgraded);
    }
    let Some((scheme, rest)) = source.split_once("://") else {
        return source.strip_suffix(':').is_some_and(scheme_ok);
    };
    if !scheme_ok(scheme) {
        return false;
    }
    let (authority, path) = rest.find('/').map_or((rest, ""), |i| rest.split_at(i));
    let bracket = authority.rfind(']').map_or(0, |i| i + 1);
    let (host, port) = match authority[bracket..].rfind(':') {
        Some(i) => (&authority[..bracket + i], Some(&authority[bracket + i + 1..])),
        None => (authority, None),
    };
    let target = url.host_str().unwrap_or_default();
    let host_ok = match host.strip_prefix('*') {
        Some("") => true,
        Some(suffix) => suffix.starts_with('.') && target.len() > suffix.len() && target.ends_with(suffix),
        None => host == target,
    };
    let default = if scheme == "wss" { 443 } else { 80 };
    let actual = url.port_or_known_default();
    let port_ok = match port {
        Some("*") => true,
        Some(p) => p.parse().ok() == actual || (p == "80" && actual == Some(443)),
        None => actual == Some(default) || (default == 80 && actual == Some(443)),
    };
    let path_ok = match path {
        "" | "/" => true,
        p if p.ends_with('/') => url.path().starts_with(p),
        p => url.path() == p,
    };
    host_ok && port_ok && path_ok
}

/// The Fetch Standard's bad ports: other protocols' own, where a handshake could be read as a command.
fn is_bad_port(port: u16) -> bool {
    matches!(
        port,
        0 | 1 | 7 | 9 | 11 | 13 | 15 | 17 | 19..=23 | 25 | 37 | 42 | 43 | 53 | 69 | 77 | 79 | 87 | 95 | 101..=104 | 109..=111 | 113
            | 115 | 117 | 119 | 123 | 135 | 137 | 139 | 143 | 161 | 179 | 389 | 427 | 465 | 512..=515 | 526 | 530..=532 | 540 | 548
            | 554 | 556 | 563 | 587 | 601 | 636 | 989 | 990 | 993 | 995 | 1719 | 1720 | 1723 | 2049 | 3659 | 4045 | 4190 | 5060 | 5061
            | 6000 | 6566 | 6665..=6669 | 6679 | 6697 | 10080
    )
}

/// `127.0.0.0/8`, `[::1]`, `localhost` and `*.localhost`.
fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => rustkit_http::is_local_name(name),
        None => false,
    }
}

impl FetchPolicy {
    /// The page's `connect-src`, for its sockets.
    pub fn with_connect_src(mut self, connect_src: ConnectSrc) -> Self {
        self.connect_src = connect_src;
        self
    }

    /// The values of the page's `Content-Security-Policy` headers.
    pub fn response_policies(&self) -> &[String] {
        &self.connect_src.response
    }

    /// What can be told before any of it reaches the network. The http(s) URL the socket goes by.
    fn check_web_socket(&self, url: &Url) -> Result<Url, Denial> {
        let target = http_url(url).ok_or_else(|| Denial::Scheme(url.scheme().to_string()))?;
        if mixed_content(&self.container, url, RequestDestination::WebSocket, false) != MixedContent::Allowed {
            return Err(Denial::MixedContent);
        }
        if !self.connect_src.allows(&self.page_url, url) {
            return Err(Denial::Csp);
        }
        match target.port_or_known_default() {
            Some(port) if !is_bad_port(port) => Ok(target),
            _ => Err(Denial::Network("a port no socket may use".into())),
        }
    }

    async fn open_web_socket(&self, loader: &ResourceLoader, request: &WebSocketRequest) -> Result<Opened, Denial> {
        let target = self.check_web_socket(&request.url)?;
        if !request.metas.allows(&self.page_url, &request.url) {
            return Err(Denial::Csp);
        }
        if !self.take_request_token() {
            return Err(Denial::BudgetExhausted);
        }
        let mut page = self.cancel.subscribe();
        let same_origin = self.page_url.origin() == target.origin();
        let origin = self.page_origin.serialize();
        let open = loader.open_web_socket(request, &self.page_url, &origin, &self.cookie_site, self.address_policy(&target), same_origin);
        tokio::select! {
            biased;
            _ = async { let _ = page.wait_for(|c| *c).await; } => Err(Denial::Cancelled),
            opened = tokio::time::timeout(HANDSHAKE_TIMEOUT, open) => match opened {
                Ok(opened) => opened.map_err(crate::policy::map_net_error),
                Err(_) => Err(Denial::Timeout),
            },
        }
    }

    /// Open a socket for the page: its end of it, and the connection for a network task to run.
    /// `wake` is called when there is something to take; `opened` once, with how the handshake went.
    pub fn start_web_socket(
        self: Arc<Self>,
        loader: Arc<ResourceLoader>,
        request: WebSocketRequest,
        wake: Arc<dyn Fn() + Send + Sync>,
        opened: impl FnOnce(Result<(), &Denial>) + Send + 'static,
    ) -> (Handle, impl Future<Output = ()> + Send + 'static) {
        let (handle, line) = line(self.sockets.received.clone(), wake);
        let place = self.sockets.place();
        let connection = async move {
            let _place = &place;
            let full = place.is_none();
            line.run(async move {
                let result = if full { Err(Denial::BudgetExhausted) } else { self.open_web_socket(&loader, &request).await };
                opened(result.as_ref().map(|_| ()));
                result.map_err(|denial| match denial {
                    Denial::Csp => Incoming::Blocked,
                    _ => Incoming::failure(),
                })
            })
            .await;
        };
        (handle, connection)
    }
}

impl ResourceLoader {
    async fn open_web_socket(
        &self,
        request: &WebSocketRequest,
        page: &Url,
        origin: &str,
        site: &CookieSite,
        address_policy: AddressPolicy,
        with_cookies: bool,
    ) -> Result<Opened, NetError> {
        let test_server = self.config.any_loopback_web_socket && is_loopback(&request.url);
        // A replayed page has no socket servers behind it, and must not reach the real ones. A test host's
        // is on this computer, beside the proxy its pages come from.
        if self.config.replay_proxy.is_some() && !test_server {
            return Err(NetError::RequestFailed("no WebSocket in a replay".into()));
        }
        let address_policy = if test_server {
            AddressPolicy::Custom(Arc::new(|a| a.ip().is_loopback()))
        } else {
            if let Some(interceptor) = &self.interceptor {
                let interceptor = interceptor.read().await;
                if !http_url(&request.url).is_some_and(|url| interceptor.permits_origin(&url)) {
                    return Err(NetError::Blocked(None));
                }
                let asked = Request::get(request.url.clone()).referrer(page.clone()).destination(RequestDestination::WebSocket);
                match interceptor.intercept(&asked).await {
                    InterceptAction::Allow => {}
                    InterceptAction::BlockedBy(reason) => return Err(NetError::Blocked(Some(reason))),
                    // There is no other place to send a socket to.
                    _ => return Err(NetError::Blocked(None)),
                }
            }
            address_policy
        };
        let mut client = self.client.clone().with_address_policy(address_policy);
        if !with_cookies {
            client = client.with_cookies(None);
        }
        let ask = Handshake { url: &request.url, origin, protocols: &request.protocols, accept_language: &self.config.accept_language, site };
        Ok(client.open_websocket(&ask).await?)
    }
}

#[cfg(test)]
#[path = "web_socket_tests.rs"]
mod tests;
