//! Connection pooling (HTTP/2 multiplexing + HTTP/1.1 keep-alive) and async TTL DNS cache.
//!
//! Sharing one [`ConnectionPool`] across requests eliminates repeated TCP + TLS handshakes and
//! repeated blocking `getaddrinfo` lookups per subresource. Every pooled connection is keyed by
//! `(scheme, host, port, policy_tag)` so an `AddressPolicy::Any` connection is never reused by
//! `AddressPolicy::PublicOnly` or a different `AddressPolicy::Custom` policy.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use tokio::io::{AsyncRead, AsyncWrite, BufReader};
use tokio::sync::futures::OwnedNotified;
use tokio::sync::Notify;
use tokio_rustls::client::TlsStream;

use crate::addr::{is_local_name, AddressPolicy, Resolve};
use crate::exchange::{self, Connection};
use crate::session::{self, changes_nothing, Check, Failed, Line, Moment, Session, Watch};
use crate::{
    network, add_header, answered, body_cap, decode_content_encoding_capped, h2_client_builder,
    h2_request_headers, Client, HttpError, NegotiatedProtocol, RawResponse,
};
use http::{HeaderMap, Method, Version};
use tracing::debug;
use url::Url;

/// How long resolved DNS answers stay fresh in the in-memory cache.
const DNS_TTL: Duration = Duration::from_secs(60);
/// Maximum number of `(host, port)` entries retained in the DNS cache.
const DNS_MAX_ENTRIES: usize = 512;
/// Maximum idle HTTP/1.1 sockets retained per origin key (matches Chrome's 6 sockets/origin).
const H1_MAX_IDLE_PER_HOST: usize = 6;
/// Maximum total idle HTTP/1.1 sockets across all origins in one pool.
const H1_MAX_IDLE_TOTAL: usize = 64;
/// How long an idle HTTP/1.1 socket may sit in the pool before being discarded.
const H1_IDLE_TTL: Duration = Duration::from_secs(60);
/// How long an HTTP/2 connection may bring nothing before a new request goes to another.
const H2_IDLE_TTL: Duration = Duration::from_secs(120);

/// Distinguishes address-policy domains in pool keys so connections vetted under one policy
/// cannot be handed to a request with a stricter or different policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum PolicyTag {
    Any,
    PublicOnly,
    LoopbackPort(u16),
    PublicOrOrigin { ip: Option<IpAddr>, port: u16 },
    Custom(u64),
}

impl PolicyTag {
    pub(crate) fn for_policy(policy: &AddressPolicy) -> Self {
        static NEXT_CUSTOM: AtomicU64 = AtomicU64::new(1);
        match policy {
            AddressPolicy::Any => PolicyTag::Any,
            AddressPolicy::PublicOnly => PolicyTag::PublicOnly,
            AddressPolicy::LoopbackPort(port) => PolicyTag::LoopbackPort(*port),
            AddressPolicy::PublicOrOrigin { ip, port } => PolicyTag::PublicOrOrigin { ip: *ip, port: *port },
            AddressPolicy::Custom(_) => PolicyTag::Custom(NEXT_CUSTOM.fetch_add(1, Ordering::Relaxed)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct PoolKey {
    pub(crate) scheme: String,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) policy: PolicyTag,
}

impl PoolKey {
    pub(crate) fn new(scheme: &str, host: &str, port: u16, policy: PolicyTag) -> Self {
        Self {
            scheme: scheme.to_ascii_lowercase(),
            host: host.to_ascii_lowercase(),
            port,
            policy,
        }
    }
}

/// An HTTP/1.1 stream stored in the idle pool (plain TCP or TLS over TCP).
pub(crate) enum H1Stream {
    Plain(Connection),
    Tls(Box<TlsStream<Connection>>),
}

impl AsyncRead for H1Stream {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        match self.get_mut() {
            H1Stream::Plain(s) => std::pin::Pin::new(s).poll_read(cx, buf),
            H1Stream::Tls(s) => std::pin::Pin::new(&mut **s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for H1Stream {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<io::Result<usize>> {
        match self.get_mut() {
            H1Stream::Plain(s) => std::pin::Pin::new(s).poll_write(cx, buf),
            H1Stream::Tls(s) => std::pin::Pin::new(&mut **s).poll_write(cx, buf),
        }
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        match self.get_mut() {
            H1Stream::Plain(s) => std::pin::Pin::new(s).poll_flush(cx),
            H1Stream::Tls(s) => std::pin::Pin::new(&mut **s).poll_flush(cx),
        }
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        match self.get_mut() {
            H1Stream::Plain(s) => std::pin::Pin::new(s).poll_shutdown(cx),
            H1Stream::Tls(s) => std::pin::Pin::new(&mut **s).poll_shutdown(cx),
        }
    }
}

struct IdleH1 {
    reader: BufReader<H1Stream>,
    stored_at: Moment,
}

struct DnsEntry {
    addrs: Vec<SocketAddr>,
    expires_at: Instant,
}

#[derive(Default)]
struct DnsState {
    entries: HashMap<(String, u16), DnsEntry>,
    in_flight: HashMap<(String, u16), Arc<Notify>>,
}

/// Async TTL DNS cache with singleflight deduplication for concurrent lookups of the same host.
#[derive(Default)]
pub(crate) struct DnsCache {
    state: Mutex<DnsState>,
}

impl DnsCache {
    /// Resolve `(host, port)` using `resolver` with TTL caching and singleflight coalescing.
    /// Every returned address must still be vetted against `AddressPolicy` by the caller.
    pub(crate) async fn resolve(
        &self,
        resolver: &dyn Resolve,
        host: &str,
        port: u16,
    ) -> Result<Vec<SocketAddr>, HttpError> {
        let host_clean = host.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = host_clean.parse::<IpAddr>() {
            return Ok(vec![SocketAddr::new(ip, port)]);
        }
        if is_local_name(host_clean) {
            return Ok(vec![
                SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), port),
                SocketAddr::new(IpAddr::V6(std::net::Ipv6Addr::LOCALHOST), port),
            ]);
        }

        let key = (host_clean.to_ascii_lowercase(), port);
        loop {
            let wait = {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let now = Instant::now();
                if let Some(entry) = state.entries.get(&key) {
                    if now < entry.expires_at {
                        return Ok(entry.addrs.clone());
                    }
                    state.entries.remove(&key);
                }
                if let Some(notify) = state.in_flight.get(&key) {
                    // Made under the lock: a lookup that ends before it is waited for still wakes it.
                    Some(Arc::clone(notify).notified_owned())
                } else {
                    state.in_flight.insert(key.clone(), Arc::new(Notify::new()));
                    None
                }
            };
            if let Some(ended) = wait {
                ended.await;
                continue;
            }
            // Guard ensures `in_flight` is always cleared even if this future is cancelled.
            struct InFlightGuard<'a> {
                cache: &'a DnsCache,
                key: (String, u16),
            }
            impl Drop for InFlightGuard<'_> {
                fn drop(&mut self) {
                    let notify = self
                        .cache
                        .state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .in_flight
                        .remove(&self.key);
                    if let Some(notify) = notify {
                        notify.notify_waiters();
                    }
                }
            }
            let _guard = InFlightGuard { cache: self, key: key.clone() };
            let resolved = resolver
                .resolve(host_clean, port)
                .await
                .map_err(|e| HttpError::LookupFailed(e.to_string()))?;
            if resolved.is_empty() {
                return Err(HttpError::LookupFailed("the name has no addresses".into()));
            }
            {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let now = Instant::now();
                if state.entries.len() >= DNS_MAX_ENTRIES {
                    state.entries.retain(|_, v| now < v.expires_at);
                    if state.entries.len() >= DNS_MAX_ENTRIES {
                        state.entries.clear();
                    }
                }
                state.entries.insert(
                    key.clone(),
                    DnsEntry {
                        addrs: resolved.clone(),
                        expires_at: now + DNS_TTL,
                    },
                );
            }
            return Ok(resolved);
        }
    }
}

#[derive(Default)]
struct H1PoolState {
    by_key: HashMap<PoolKey, VecDeque<IdleH1>>,
    total: usize,
}

#[derive(Default)]
struct H2PoolState {
    sessions: HashMap<PoolKey, Session>,
    /// Origins that recently negotiated HTTP/1.1 over TLS: skip H2 singleflight so parallel
    /// HTTP/1.1 HTTPS requests can open up to 6 concurrent sockets without waiting on each other.
    h1_known: HashMap<PoolKey, Instant>,
    /// Singleflight map for origins currently performing an HTTPS/H2 handshake so parallel
    /// requests to the same origin coalesce onto one multiplexed HTTP/2 session.
    connecting: HashMap<PoolKey, Arc<Notify>>,
}

/// Shared connection pool and DNS cache for [`crate::Client`].
///
/// Clone-cheap via `Arc<ConnectionPool>`; intended to be shared across tabs/views of a browser
/// profile while tests default to an isolated pool per client.
#[derive(Default)]
pub struct ConnectionPool {
    check: Check,
    dns: DnsCache,
    h1: Mutex<H1PoolState>,
    h2: Mutex<H2PoolState>,
}

impl std::fmt::Debug for ConnectionPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionPool").finish_non_exhaustive()
    }
}

/// Guard returned by [`ConnectionPool::begin_https_connect`] that wakes waiting requests when
/// the initial handshake finishes (whether it negotiated H2, HTTP/1.1, or failed).
pub(crate) struct H2ConnectGuard {
    pool: Arc<ConnectionPool>,
    key: PoolKey,
}

impl Drop for H2ConnectGuard {
    fn drop(&mut self) {
        let notify = self
            .pool
            .h2
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .connecting
            .remove(&self.key);
        if let Some(notify) = notify {
            notify.notify_waiters();
        }
    }
}

/// A connection just opened, and what it speaks.
enum Dialed {
    H2(Session),
    Http1(BufReader<H1Stream>),
}

/// What came of a request over an idle HTTP/1.1 connection.
enum Idle {
    /// There is none.
    None,
    Answered(Result<RawResponse, HttpError>),
    /// It was closed, and the request may be sent on another.
    Again,
}

pub(crate) enum H2Lookup {
    Ready(Session),
    /// Made under the pool's lock: a handshake that ends before it is waited for still wakes it.
    Wait(OwnedNotified),
    Connect(H2ConnectGuard),
    /// Origin recently negotiated HTTP/1.1: connect directly without H2 singleflight.
    KnownHttp1,
}

impl ConnectionPool {
    /// Create a new empty connection pool and DNS cache.
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub(crate) fn with_check(check: Check) -> Self {
        Self { check, ..Self::default() }
    }

    pub(crate) fn dns(&self) -> &DnsCache {
        &self.dns
    }

    /// Take an idle HTTP/1.1 connection for `key` if a fresh one exists.
    pub(crate) fn take_h1(&self, key: &PoolKey) -> Option<BufReader<H1Stream>> {
        let mut guard = self.h1.lock().unwrap_or_else(|e| e.into_inner());
        let state = &mut *guard;
        let queue = state.by_key.get_mut(key)?;
        // LIFO favors the most recently used socket (least likely to have been closed by server).
        while let Some(idle) = queue.pop_back() {
            state.total = state.total.saturating_sub(1);
            let IdleH1 { mut reader, stored_at } = idle;
            if stored_at.ago() < H1_IDLE_TTL && is_open(&mut reader) {
                if queue.is_empty() {
                    state.by_key.remove(key);
                }
                return Some(reader);
            }
        }
        state.by_key.remove(key);
        None
    }

    /// Return a clean, keep-alive HTTP/1.1 connection to the pool for reuse.
    pub(crate) fn put_h1(&self, key: PoolKey, reader: BufReader<H1Stream>) {
        // Never pool a stream with unread trailing bytes already buffered in `BufReader`.
        if !reader.buffer().is_empty() {
            return;
        }
        let mut guard = self.h1.lock().unwrap_or_else(|e| e.into_inner());
        let state = &mut *guard;
        // Prune expired entries opportunistically when near the global cap.
        if state.total >= H1_MAX_IDLE_TOTAL {
            let mut removed = 0usize;
            state.by_key.retain(|_, q| {
                let before = q.len();
                q.retain(|idle| idle.stored_at.ago() < H1_IDLE_TTL);
                removed += before - q.len();
                !q.is_empty()
            });
            state.total = state.total.saturating_sub(removed);
        }
        // Evict one oldest socket globally if still at capacity.
        if state.total >= H1_MAX_IDLE_TOTAL {
            let oldest_key = state
                .by_key
                .iter()
                .filter_map(|(k, q)| q.front().map(|idle| (k.clone(), idle.stored_at)))
                .min_by_key(|(_, t)| t.order())
                .map(|(k, _)| k);
            if let Some(old_k) = oldest_key {
                if let Some(q) = state.by_key.get_mut(&old_k) {
                    if q.pop_front().is_some() {
                        state.total = state.total.saturating_sub(1);
                    }
                    if q.is_empty() {
                        state.by_key.remove(&old_k);
                    }
                }
            }
        }
        let q = state.by_key.entry(key).or_default();
        while q.len() >= H1_MAX_IDLE_PER_HOST {
            q.pop_front();
            state.total = state.total.saturating_sub(1);
        }
        q.push_back(IdleH1 { reader, stored_at: Moment::now() });
        state.total += 1;
    }

    /// Look up an active HTTP/2 session for `key`, wait for an in-progress handshake to the same
    /// origin, or claim the handshake slot.
    pub(crate) fn lookup_or_connect_h2(self: &Arc<Self>, key: &PoolKey) -> H2Lookup {
        let mut state = self.h2.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        if let Some(session) = state.sessions.get(key) {
            // What counts is what came in: a request is no sign that the connection lives.
            if session.line.pulse.age() < H2_IDLE_TTL {
                return H2Lookup::Ready(session.clone());
            }
            state.sessions.remove(key);
        }
        if let Some(&seen) = state.h1_known.get(key) {
            if now.saturating_duration_since(seen) < H1_IDLE_TTL {
                return H2Lookup::KnownHttp1;
            }
            state.h1_known.remove(key);
        }
        if let Some(notify) = state.connecting.get(key) {
            return H2Lookup::Wait(Arc::clone(notify).notified_owned());
        }
        state.connecting.insert(key.clone(), Arc::new(Notify::new()));
        H2Lookup::Connect(H2ConnectGuard {
            pool: Arc::clone(self),
            key: key.clone(),
        })
    }

    /// Record that `key` negotiated HTTP/1.1 over TLS so concurrent requests don't serialize.
    pub(crate) fn note_https_h1(&self, key: PoolKey) {
        let mut state = self.h2.lock().unwrap_or_else(|e| e.into_inner());
        state.h1_known.insert(key, Instant::now());
    }

    /// Register a newly negotiated HTTP/2 multiplexed session for `key`.
    pub(crate) fn put_h2(&self, key: PoolKey, session: Session) {
        let mut state = self.h2.lock().unwrap_or_else(|e| e.into_inner());
        state.h1_known.remove(&key);
        state.sessions.insert(key, session);
    }

    #[cfg(test)]
    pub(crate) fn h2_sessions(&self) -> Vec<Session> {
        self.h2.lock().unwrap().sessions.values().cloned().collect()
    }

    /// This connection takes no new requests; another that is there for `key` by now stays.
    pub(crate) fn remove_h2(&self, key: &PoolKey, line: &Arc<Line>) {
        let mut state = self.h2.lock().unwrap_or_else(|e| e.into_inner());
        if state.sessions.get(key).is_some_and(|session| Arc::ptr_eq(&session.line, line)) {
            state.sessions.remove(key);
        }
    }
}

/// Whether an idle connection is one still: a server that closed it, or says something nobody asked for,
/// is seen before a request is written.
fn is_open(reader: &mut BufReader<H1Stream>) -> bool {
    let mut byte = [0u8; 1];
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    std::pin::Pin::new(reader.get_mut()).poll_read(&mut cx, &mut tokio::io::ReadBuf::new(&mut byte)).is_pending()
}

pub(crate) fn response_allows_keep_alive(version: Version, headers: &HeaderMap) -> bool {
    let mut saw_keep_alive = false;
    for value in headers.get_all(http::header::CONNECTION) {
        if let Ok(text) = value.to_str() {
            for token in text.split(',').map(str::trim) {
                if token.eq_ignore_ascii_case("close") {
                    return false;
                }
                if token.eq_ignore_ascii_case("keep-alive") {
                    saw_keep_alive = true;
                }
            }
        }
    }
    match version {
        Version::HTTP_11 => true,
        Version::HTTP_10 => saw_keep_alive,
        _ => false,
    }
}

impl Client {
    /// HTTPS request with HTTP/2 multiplexing and HTTP/1.1 keep-alive pooling.
    pub(crate) async fn request_https(
        &self,
        host: &str,
        port: u16,
        method: &Method,
        url: &Url,
        headers: &HeaderMap,
        body: &Option<Bytes>,
    ) -> Result<RawResponse, HttpError> {
        let key = PoolKey::new("https", host, port, self.policy_tag);
        // A request is sent again once at most, and then on a connection that was not idle.
        let mut repeated = false;
        loop {
            if !repeated {
                match self.over_idle_http1(&key, host, method, url, headers, body).await {
                    Idle::None => {}
                    Idle::Answered(answer) => return answer,
                    Idle::Again => repeated = true,
                }
            }

            let (session, reused) = match self.pool.lookup_or_connect_h2(&key) {
                H2Lookup::Ready(session) => (session, true),
                H2Lookup::Wait(ended) => {
                    ended.await;
                    continue;
                }
                H2Lookup::Connect(guard) => match self.dial(&key, host, Some(guard)).await? {
                    Dialed::H2(session) => (session, false),
                    Dialed::Http1(reader) => return self.over_new_http1(key, reader, host, method, url, headers, body).await,
                },
                H2Lookup::KnownHttp1 => match self.dial(&key, host, None).await? {
                    Dialed::H2(session) => (session, false),
                    Dialed::Http1(reader) => return self.over_new_http1(key, reader, host, method, url, headers, body).await,
                },
            };
            let line = Arc::clone(&session.line);
            let answer = match line.about_to_send(method).await {
                Ok(()) => {
                    let _watch = Watch::new(&self.pool, &key, Arc::clone(&line), self.config.timeout);
                    self.send_request_h2_on(session.sender, Some(&line), method, url, headers, body).await
                }
                Err(ended) => Err(ended),
            };
            match answer {
                Ok(raw) => return Ok(raw),
                Err(failed) => {
                    self.pool.remove_h2(&key, &line);
                    if repeated || !failed.may_repeat(method, reused) {
                        return Err(failed.error);
                    }
                    debug!(error = %failed.error, how = ?failed.how, "sent again on a new connection");
                    repeated = true;
                }
            }
        }
    }

    /// The request over an idle HTTP/1.1 connection, if there is one.
    async fn over_idle_http1(
        &self,
        key: &PoolKey,
        host: &str,
        method: &Method,
        url: &Url,
        headers: &HeaderMap,
        body: &Option<Bytes>,
    ) -> Idle {
        let Some(mut reader) = self.pool.take_h1(key) else {
            return Idle::None;
        };
        exchange::begin();
        match self.send_request_buffered(&mut reader, host, method, url, headers, body).await {
            Ok((raw, reusable)) => {
                if reusable {
                    self.pool.put_h1(key.clone(), reader);
                }
                Idle::Answered(Ok(raw))
            }
            // The server closed it while it was idle.
            Err(_) if exchange::nothing_sent() => Idle::Again,
            Err(HttpError::IoError(_)) if changes_nothing(method) && exchange::nothing_heard() => Idle::Again,
            Err(e) => Idle::Answered(Err(e)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn over_new_http1(
        &self,
        key: PoolKey,
        mut reader: BufReader<H1Stream>,
        host: &str,
        method: &Method,
        url: &Url,
        headers: &HeaderMap,
        body: &Option<Bytes>,
    ) -> Result<RawResponse, HttpError> {
        let (raw, reusable) = self.send_request_buffered(&mut reader, host, method, url, headers, body).await?;
        if reusable {
            self.pool.put_h1(key, reader);
        }
        Ok(raw)
    }

    /// Opens a connection for `key` on the network runtime, which it then belongs to. An HTTP/2 one is in
    /// the pool before `guard` lets those go on that wait for it.
    async fn dial(&self, key: &PoolKey, host: &str, guard: Option<H2ConnectGuard>) -> Result<Dialed, HttpError> {
        let (client, key, host) = (self.clone(), key.clone(), host.to_string());
        network::run(async move {
            let stream = client.connect(&host, key.port).await?;
            if key.scheme != "https" {
                return Ok(Dialed::Http1(BufReader::new(H1Stream::Plain(stream))));
            }
            let addr = format!("{host}:{}", key.port);
            let (tls_stream, negotiated) = client.connect_tls(&host, &addr, stream).await?;
            let dialed = match negotiated {
                NegotiatedProtocol::H2 => {
                    let pulse = tls_stream.get_ref().0.pulse();
                    let (sender, connection) = h2_client_builder()
                        .handshake(tls_stream)
                        .await
                        .map_err(|e| HttpError::ConnectionFailed(format!("h2 handshake: {e}")))?;
                    let session = Session::new(sender, pulse, client.pool.check);
                    let (pool, ended, line) = (Arc::clone(&client.pool), key.clone(), Arc::clone(&session.line));
                    tokio::spawn(async move {
                        session::drive(connection, &line).await;
                        pool.remove_h2(&ended, &line);
                        line.end();
                    });
                    client.pool.put_h2(key, session.clone());
                    Dialed::H2(session)
                }
                NegotiatedProtocol::Http1 => {
                    client.pool.note_https_h1(key);
                    Dialed::Http1(BufReader::new(H1Stream::Tls(Box::new(tls_stream))))
                }
            };
            drop(guard);
            Ok(dialed)
        })
        .await
    }

    /// Handshake a single HTTP/2 stream and send one request over it (used by streaming downloads
    /// and H2 unit tests).
    pub(crate) async fn send_request_h2<S>(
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
        let (send_request, connection) = h2_client_builder()
            .handshake(stream)
            .await
            .map_err(|e| HttpError::ConnectionFailed(format!("h2 handshake: {e}")))?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        Ok(self.send_request_h2_on(send_request, None, method, url, headers, body).await?)
    }

    /// Send one request over a pooled (or freshly negotiated) HTTP/2 connection. `line`: that connection,
    /// if others may be on it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn send_request_h2_on(
        &self,
        send_request: h2::client::SendRequest<Bytes>,
        line: Option<&Arc<Line>>,
        method: &Method,
        url: &Url,
        headers: &HeaderMap,
        body: &Option<Bytes>,
    ) -> Result<RawResponse, Failed> {
        let mut send_request = send_request
            .ready()
            .await
            .map_err(|e| Failed::opening("h2 ready", &e))?;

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
            .map_err(|e| Failed::opening("h2 send", &e))?;
        exchange::moved();
        if let Some(b) = body {
            send_stream
                .send_data(b.clone(), true)
                .map_err(|e| HttpError::ConnectionFailed(format!("h2 body: {e}")))?;
            exchange::moved();
        }

        let response = response_fut.await.map_err(Failed::waiting)?;
        exchange::moved();
        let status = response.status();
        answered(status);
        let mut response_headers = HeaderMap::new();
        for (name, value) in response.headers() {
            add_header(&mut response_headers, name.clone(), value.clone())?;
        }

        let mut recv = response.into_body();
        if let Some(slot) = self
            .sink
            .as_ref()
            .filter(|slot| {
                let _waiting = line.map(|line| line.waiting());
                slot.takes(url, status, &response_headers)
            })
        {
            let mut encoded_len = 0;
            while let Some(chunk) = recv.data().await {
                let chunk = chunk.map_err(|e| HttpError::InvalidResponse(format!("h2 body read: {e}")))?;
                exchange::moved();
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
            exchange::moved();
            collected.extend_from_slice(&chunk);
            if collected.len() > body_cap(self.max_body) {
                return Err(HttpError::BodyTooLarge(body_cap(self.max_body)).into());
            }
            // Flow control: hand the window back or the peer stalls at 64KB.
            let _ = recv.flow_control().release_capacity(chunk.len());
        }

        let encoded_len = collected.len() as u64;
        let body =
            decode_content_encoding_capped(Bytes::from(collected), &mut response_headers, self.max_body)?;

        Ok(RawResponse {
            status,
            version: Version::HTTP_2,
            headers: response_headers,
            body,
            encoded_len,
        })
    }

    /// HTTP request with HTTP/1.1 keep-alive pooling.
    pub(crate) async fn request_http(
        &self,
        host: &str,
        port: u16,
        method: &Method,
        url: &Url,
        headers: &HeaderMap,
        body: &Option<Bytes>,
    ) -> Result<RawResponse, HttpError> {
        let key = PoolKey::new("http", host, port, self.policy_tag);
        if let Idle::Answered(answer) = self.over_idle_http1(&key, host, method, url, headers, body).await {
            return answer;
        }
        let Dialed::Http1(reader) = self.dial(&key, host, None).await? else {
            return Err(HttpError::ConnectionFailed("HTTP/2 without TLS".into()));
        };
        self.over_new_http1(key, reader, host, method, url, headers, body).await
    }

    /// Warm the DNS cache and connection pool for `url`'s origin (`<link rel="preconnect">`).
    /// Only connects to addresses permitted by this client's `AddressPolicy`.
    pub async fn preconnect(&self, url: &Url) {
        let scheme = url.scheme();
        if !matches!(scheme, "http" | "https") {
            return;
        }
        let Some(host) = url.host_str() else {
            return;
        };
        let port = url.port_or_known_default().unwrap_or(if scheme == "https" { 443 } else { 80 });
        let key = PoolKey::new(scheme, host, port, self.policy_tag);
        let guard = if scheme == "https" {
            match self.pool.lookup_or_connect_h2(&key) {
                H2Lookup::Ready(_) | H2Lookup::Wait(_) => return,
                H2Lookup::Connect(guard) => Some(guard),
                H2Lookup::KnownHttp1 => None,
            }
        } else {
            if let Some(existing) = self.pool.take_h1(&key) {
                self.pool.put_h1(key, existing);
                return;
            }
            None
        };
        if let Ok(Dialed::Http1(reader)) = self.dial(&key, host, guard).await {
            self.pool.put_h1(key, reader);
        }
    }
}
