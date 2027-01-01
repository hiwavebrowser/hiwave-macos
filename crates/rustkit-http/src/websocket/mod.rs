//! A WebSocket client (RFC 6455): the opening handshake over this crate's sockets, TLS and cookies
//! ([`Client::open_websocket`]), and the open connection ([`Opened::run`]). [`frame`] is the parser.
//!
//! Extensions: none is offered (`permessage-deflate` is not implemented), so a server that answers with
//! one is refused. Redirects are not followed and a 401 is not answered, as in Chrome.

pub mod frame;
mod sha1;
#[cfg(test)]
mod frame_tests;
#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use http::header::{self, HeaderMap, HeaderValue};
use http::Method;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_rustls::rustls::crypto::SecureRandom;
use tokio::sync::{mpsc, oneshot, Notify, OwnedSemaphorePermit, Semaphore};
use url::Url;

use crate::{parse_status_line, Client, CookieSite, CookieSource, HttpError};
use frame::{Decoder, Event, Opcode};

/// The most a server may answer before its first frame.
const MAX_HEAD: usize = 256 * 1024;
/// One read, and one step of a long write.
const CHUNK: usize = 64 * 1024;
/// How long the server has to close the connection once both sides have said Close (Chrome: 2 s), and a
/// last Close frame has to leave.
const LINGER: Duration = Duration::from_secs(2);
/// How long the server has to answer the page's Close (Chrome: 60 s).
const CLOSE_ANSWER: Duration = Duration::from_secs(60);
/// The largest message taken from a server.
pub const MAX_MESSAGE_BYTES: usize = 128 * 1024 * 1024;
/// What one connection may have received and its page not yet taken, in KiB; past it the socket is not
/// read, so the server waits. A larger message has the whole of it to itself.
const QUEUE_KIB: usize = 4 * 1024;

/// What an opening handshake asks for.
pub struct Handshake<'a> {
    /// `ws:` or `wss:`.
    pub url: &'a Url,
    pub origin: &'a str,
    pub protocols: &'a [String],
    pub accept_language: &'a str,
    /// Who asks, for `SameSite` cookies.
    pub site: &'a CookieSite,
}

/// The http(s) URL a WebSocket URL's connection, cookies and origin go by.
pub fn http_url(url: &Url) -> Option<Url> {
    let rest = url.as_str().strip_prefix(url.scheme())?;
    let scheme = match url.scheme() {
        "ws" => "http",
        "wss" => "https",
        _ => return None,
    };
    Url::parse(&format!("{scheme}{rest}")).ok()
}

trait Io: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Io for T {}

/// A connection whose handshake is done.
pub struct Opened {
    io: Box<dyn Io>,
    /// What came with the response's head: the first frames.
    early: Vec<u8>,
    /// The subprotocol the server chose, `""` for none.
    pub protocol: String,
}

fn refused(why: &str) -> HttpError {
    HttpError::InvalidResponse(format!("WebSocket handshake: {why}"))
}

fn random<const N: usize>() -> Result<[u8; N], HttpError> {
    // TLS's own source: a mask must not be guessable (RFC 6455 §10.3).
    static SOURCE: std::sync::LazyLock<&'static dyn SecureRandom> =
        std::sync::LazyLock::new(|| tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().secure_random);
    let mut bytes = [0u8; N];
    SOURCE.fill(&mut bytes).map_err(|_| HttpError::ConnectionFailed("no random numbers".into()))?;
    Ok(bytes)
}

/// `Sec-WebSocket-Accept` for a key: public for servers in tests.
pub fn accept_for(key: &str) -> String {
    let digest = sha1::sha1(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes());
    base64::engine::general_purpose::STANDARD.encode(digest)
}

impl Client {
    /// Connect and shake hands. The address policy, the resolver, the TLS roots, the User-Agent and the
    /// cookie jar (when the client has one) are this client's own, as for any request.
    pub async fn open_websocket(&self, ask: &Handshake<'_>) -> Result<Opened, HttpError> {
        let target = http_url(ask.url).ok_or_else(|| HttpError::UnsupportedScheme(ask.url.scheme().to_string()))?;
        let host = target.host_str().ok_or_else(|| HttpError::InvalidUrl("Missing host".to_string()))?;
        let port = target.port_or_known_default().unwrap_or(80);
        let stream = self.connect(host, port).await?;
        // Frames are small and go one at a time: none waits for the answer to the one before.
        let _ = stream.set_nodelay(true);
        let mut io: Box<dyn Io> = if target.scheme() == "https" {
            Box::new(self.connect_tls_http1(host, stream).await?)
        } else {
            Box::new(stream)
        };

        let key = base64::engine::general_purpose::STANDARD.encode(random::<16>()?);
        let access = ask.site.access(&target, &Method::GET);
        let cookie = self.cookies.as_ref().and_then(|jar| jar.header_value(&target, access));
        let head = request_head(&self.config.user_agent, ask, &target, &key, cookie);
        io.write_all(&head).await?;
        io.flush().await?;

        let (status, headers, early) = read_head(&mut io).await?;
        if let Some(jar) = &self.cookies {
            for value in headers.get_all(header::SET_COOKIE) {
                jar.set(&target, value, CookieSource::Http, access);
            }
        }
        let protocol = check_answer(status, &headers, &key, ask.protocols)?;
        Ok(Opened { io, early, protocol })
    }
}

/// Chrome 148's header order and case (no client hints and no Fetch Metadata go with a handshake).
fn request_head(user_agent: &str, ask: &Handshake<'_>, target: &Url, key: &str, cookie: Option<HeaderValue>) -> Vec<u8> {
    let host = match (target.host_str().unwrap_or_default(), target.port()) {
        (host, Some(port)) => format!("{host}:{port}"),
        (host, None) => host.to_string(),
    };
    let path = &target[url::Position::BeforePath..url::Position::AfterQuery];
    let mut lines = [
        format!("GET {path} HTTP/1.1"),
        format!("Host: {host}"),
        "Connection: Upgrade".to_string(),
        "Pragma: no-cache".to_string(),
        "Cache-Control: no-cache".to_string(),
        format!("User-Agent: {user_agent}"),
        "Upgrade: websocket".to_string(),
        format!("Origin: {}", ask.origin),
        "Sec-WebSocket-Version: 13".to_string(),
        format!("Accept-Encoding: {}", crate::accept_encoding_for(target)),
        format!("Accept-Language: {}", ask.accept_language),
    ]
    .map(String::into_bytes)
    .to_vec();
    if let Some(cookie) = cookie {
        lines.push([&b"Cookie: "[..], cookie.as_bytes()].concat());
    }
    lines.push(format!("Sec-WebSocket-Key: {key}").into_bytes());
    if !ask.protocols.is_empty() {
        lines.push(format!("Sec-WebSocket-Protocol: {}", ask.protocols.join(", ")).into_bytes());
    }
    let mut out = Vec::new();
    for line in lines {
        // No value may end its line early, wherever it came from.
        out.extend(line.into_iter().filter(|b| !matches!(b, b'\r' | b'\n' | 0)));
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n");
    out
}

/// The response's status and headers, and what was read past them.
async fn read_head(io: &mut (impl AsyncRead + Unpin)) -> Result<(u16, HeaderMap, Vec<u8>), HttpError> {
    let mut read = Vec::new();
    let mut line_start = 0;
    let mut at = 0;
    let end = 'head: loop {
        while let Some(byte) = read.get(at).copied() {
            at += 1;
            if byte == b'\n' {
                let line: &[u8] = &read[line_start..at];
                if line_start > 0 && matches!(line, b"\n" | b"\r\n") {
                    break 'head at;
                }
                line_start = at;
            }
        }
        if read.len() >= MAX_HEAD {
            return Err(refused("the response's head is too large"));
        }
        let mut chunk = [0u8; 4096];
        let n = io.read(&mut chunk).await?;
        if n == 0 {
            return Err(refused("the connection closed before it was over"));
        }
        read.extend_from_slice(&chunk[..n]);
    };
    let early = read.split_off(end);
    let mut lines = read.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
    let (_, status) = parse_status_line(&String::from_utf8_lossy(lines.next().unwrap_or_default()))?;
    let mut headers = HeaderMap::new();
    for line in lines {
        let mut halves = line.splitn(2, |b| *b == b':').map(<[u8]>::trim_ascii);
        let (Some(name), Some(value)) = (halves.next(), halves.next()) else { continue };
        if let (Ok(name), Ok(value)) = (header::HeaderName::from_bytes(name), HeaderValue::from_bytes(value)) {
            headers.append(name, value);
        }
    }
    Ok((status.as_u16(), headers, early))
}

/// RFC 6455 §4.1's checks, as strict as Chrome 148's. The subprotocol chosen.
fn check_answer(status: u16, headers: &HeaderMap, key: &str, asked: &[String]) -> Result<String, HttpError> {
    let only = |name: &str| -> Result<Option<&str>, HttpError> {
        let mut values = headers.get_all(name).iter();
        let first = values.next().map(|v| v.to_str().unwrap_or_default());
        if values.next().is_some() {
            return Err(refused(&format!("more than one {name} header")));
        }
        Ok(first)
    };
    if status != 101 {
        return Err(refused(&format!("status {status}")));
    }
    if !only("upgrade")?.is_some_and(|v| v.eq_ignore_ascii_case("websocket")) {
        return Err(refused("no 'Upgrade: websocket' header"));
    }
    let connection = headers.get_all(header::CONNECTION);
    let mut tokens = connection.iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(','));
    if !tokens.any(|t| t.trim().eq_ignore_ascii_case("upgrade")) {
        return Err(refused("no 'Connection: Upgrade' header"));
    }
    if only("sec-websocket-accept")? != Some(accept_for(key).as_str()) {
        return Err(refused("a missing or wrong Sec-WebSocket-Accept"));
    }
    if headers.contains_key("sec-websocket-extensions") {
        return Err(refused("an extension that was not asked for"));
    }
    match only("sec-websocket-protocol")? {
        Some(chosen) if asked.iter().any(|p| p == chosen) => Ok(chosen.to_string()),
        Some(_) => Err(refused("a subprotocol that was not asked for")),
        None if asked.is_empty() => Ok(String::new()),
        None => Err(refused("none of the subprotocols asked for")),
    }
}

/// Bytes received and not yet handed over, for all the sockets that share one.
#[derive(Debug)]
pub struct Budget {
    used: AtomicUsize,
    max: usize,
}

impl Budget {
    pub fn new(max: usize) -> Arc<Self> {
        Arc::new(Budget { used: AtomicUsize::new(0), max })
    }

    pub fn used(&self) -> usize {
        self.used.load(Ordering::Relaxed)
    }
}

/// A part of a [`Budget`], given back on drop.
struct Charge {
    budget: Arc<Budget>,
    bytes: usize,
}

impl Charge {
    fn none(budget: &Arc<Budget>) -> Self {
        Charge { budget: budget.clone(), bytes: 0 }
    }

    /// Hold `bytes`. `false`: the budget has no room for them.
    fn grow_to(&mut self, bytes: usize) -> bool {
        let more = bytes.saturating_sub(self.bytes);
        if self.budget.used.fetch_add(more, Ordering::Relaxed).saturating_add(more) > self.budget.max {
            self.budget.used.fetch_sub(more, Ordering::Relaxed);
            return false;
        }
        self.bytes += more;
        true
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.budget.used.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

/// What happens on a connection, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    Open { protocol: String },
    Text(String),
    Binary(Vec<u8>),
    /// Never asked for: the page hears `error` and no `close` (Chrome, for a CSP refusal). Nothing follows.
    Blocked,
    /// The server has said Close; [`Incoming::Closed`] follows.
    Closing,
    /// The last one. `failed`: the client gave up on the connection (the page hears `error` first).
    Closed { code: u16, reason: String, clean: bool, failed: bool },
}

impl Incoming {
    /// It never opened, or the server broke the protocol.
    pub fn failure() -> Self {
        Incoming::Closed { code: 1006, reason: String::new(), clean: false, failed: true }
    }

    /// The connection was lost.
    fn lost() -> Self {
        Incoming::Closed { code: 1006, reason: String::new(), clean: false, failed: false }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Text(String),
    Binary(Vec<u8>),
    /// Nothing is sent after it.
    Close { code: Option<u16>, reason: String },
}

struct Queued {
    item: Incoming,
    _room: Option<OwnedSemaphorePermit>,
    _charge: Option<Charge>,
}

/// The page's end of a connection. Dropped, the connection is closed with 1001 (going away).
pub struct Handle {
    items: mpsc::UnboundedReceiver<Queued>,
    commands: mpsc::UnboundedSender<Command>,
    sent: Arc<AtomicUsize>,
    _gone: oneshot::Sender<()>,
}

impl Handle {
    /// What has come, if anything has. A connection whose task ended without a last word failed.
    pub fn next(&mut self) -> Option<Incoming> {
        match self.items.try_recv() {
            Ok(queued) => Some(queued.item),
            Err(mpsc::error::TryRecvError::Empty) => None,
            Err(mpsc::error::TryRecvError::Disconnected) => Some(Incoming::failure()),
        }
    }

    /// Something is waiting to be taken.
    pub fn has_news(&self) -> bool {
        !self.items.is_empty() || self.items.is_closed() || self.sent.load(Ordering::Relaxed) > 0
    }

    pub fn command(&self, command: Command) {
        // A connection that is over has nobody to hear it.
        let _ = self.commands.send(command);
    }

    /// Payload bytes of the page's messages that have left since the last call.
    pub fn take_sent(&self) -> usize {
        self.sent.swap(0, Ordering::Relaxed)
    }
}

/// The connection's end of a [`Handle`].
pub struct Line {
    items: mpsc::UnboundedSender<Queued>,
    room: Arc<Semaphore>,
    commands: mpsc::UnboundedReceiver<Command>,
    sent: Arc<AtomicUsize>,
    gone: oneshot::Receiver<()>,
    budget: Arc<Budget>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

/// The two ends of a connection to be. `wake` is called when the page has something to take.
pub fn line(budget: Arc<Budget>, wake: Arc<dyn Fn() + Send + Sync>) -> (Handle, Line) {
    let (items_in, items) = mpsc::unbounded_channel();
    let (commands, commands_out) = mpsc::unbounded_channel();
    let (gone_in, gone) = oneshot::channel();
    let sent = Arc::new(AtomicUsize::new(0));
    let handle = Handle { items, commands, sent: sent.clone(), _gone: gone_in };
    let line = Line { items: items_in, room: Arc::new(Semaphore::new(QUEUE_KIB)), commands: commands_out, sent, gone, budget, wake };
    (handle, line)
}

impl Line {
    /// Hand the page `item` at once; for what carries no payload.
    fn tell(&self, item: Incoming) {
        let _ = self.items.send(Queued { item, _room: None, _charge: None });
        (self.wake)();
    }

    /// Run the connection `open` makes, from the handshake to the last word. Ends early when the page's
    /// end is dropped, or closes the connection before it is open.
    /// What `open` fails with is the last word.
    pub async fn run(mut self, open: impl std::future::Future<Output = Result<Opened, Incoming>>) {
        tokio::pin!(open);
        let opened = tokio::select! {
            biased;
            _ = &mut self.gone => return,
            // Nothing can be sent before `open`: this is a close.
            command = self.commands.recv() => {
                if command.is_some() {
                    self.tell(Incoming::failure());
                }
                return;
            }
            opened = &mut open => opened,
        };
        match opened {
            Ok(opened) => {
                self.tell(Incoming::Open { protocol: opened.protocol.clone() });
                if let Some(last) = opened.run(&mut self).await {
                    self.tell(last);
                }
            }
            Err(last) => self.tell(last),
        }
    }
}

/// What the reading half asks of the writing half.
#[derive(Default)]
struct Answers {
    /// The last Ping not yet answered (§5.5.3: only the last needs an answer).
    pong: Mutex<Option<Vec<u8>>>,
    /// The Close frame that ends the connection.
    close: Mutex<Option<Vec<u8>>>,
    ready: Notify,
    /// A Close frame has been sent, or is about to be.
    closing: AtomicBool,
}

impl Answers {
    fn close_with(&self, body: Vec<u8>) {
        *self.close.lock().unwrap_or_else(|e| e.into_inner()) = Some(body);
        self.ready.notify_one();
    }
}

/// The page's end is gone.
struct Gone;

enum Written {
    /// The page's Close, or the answer to the server's.
    Close,
    GoingAway,
    Failed,
}

impl Opened {
    /// Until it is closed. `None`: the page went away.
    async fn run(self, line: &mut Line) -> Option<Incoming> {
        let (read, write) = tokio::io::split(self.io);
        let answers = Answers::default();
        let Line { items, room, commands, sent, gone, budget, wake } = line;
        let reading = read_frames(read, self.early, &answers, items, room, budget, wake);
        let writing = write_frames(write, &answers, commands, sent, wake);
        tokio::pin!(reading, writing);
        let mut written = None;
        let mut left = false;
        // Far away until something ends the connection.
        let deadline = tokio::time::sleep(Duration::from_secs(60 * 60 * 24 * 365));
        tokio::pin!(deadline);
        let after = |wait| tokio::time::Instant::now() + wait;
        let last = loop {
            tokio::select! {
                last = &mut reading, if !left => match last {
                    Ok(last) => break Some(last),
                    Err(Gone) => {
                        left = true;
                        deadline.as_mut().reset(after(LINGER));
                    }
                },
                how = &mut writing, if written.is_none() => {
                    match how {
                        Written::Close => deadline.as_mut().reset(after(CLOSE_ANSWER)),
                        Written::GoingAway => return None,
                        // What the server still says may be read, but not for long.
                        Written::Failed => deadline.as_mut().reset(after(LINGER)),
                    }
                    written = Some(());
                }
                _ = &mut *gone, if !left => {
                    left = true;
                    if written.is_some() {
                        return None;
                    }
                    deadline.as_mut().reset(after(LINGER));
                }
                _ = &mut deadline => break Some(Incoming::lost()),
            }
        };
        if left {
            return None;
        }
        if written.is_none() && answers.closing.load(Ordering::Relaxed) {
            let _ = tokio::time::timeout(LINGER, &mut writing).await;
        }
        last
    }
}

/// Reads until the connection is over, and says how it ended.
async fn read_frames(
    mut io: impl AsyncRead + Unpin,
    early: Vec<u8>,
    answers: &Answers,
    items: &mpsc::UnboundedSender<Queued>,
    room: &Arc<Semaphore>,
    budget: &Arc<Budget>,
    wake: &Arc<dyn Fn() + Send + Sync>,
) -> Result<Incoming, Gone> {
    let mut decoder = Decoder::new(MAX_MESSAGE_BYTES.min(budget.max));
    let mut charge = Charge::none(budget);
    let mut buffer = early;
    loop {
        let mut input = buffer.as_slice();
        loop {
            // A message's bytes are paid for before it is handed over.
            let step = decoder.next(&mut input);
            let held = match &step {
                Ok(Some(Event::Text(s))) => s.len(),
                Ok(Some(Event::Binary(b))) => b.len(),
                _ => decoder.buffered(),
            };
            let step = if charge.grow_to(held) { step } else { Err(frame::Violation::TooBig) };
            let item = match step {
                Ok(None) => break,
                Ok(Some(Event::Pong)) => continue,
                Ok(Some(Event::Ping(payload))) => {
                    *answers.pong.lock().unwrap_or_else(|e| e.into_inner()) = Some(payload);
                    answers.ready.notify_one();
                    continue;
                }
                Ok(Some(Event::Text(text))) => Incoming::Text(text),
                Ok(Some(Event::Binary(bytes))) => Incoming::Binary(bytes),
                Ok(Some(Event::Close { code, reason })) => {
                    let _ = items.send(Queued { item: Incoming::Closing, _room: None, _charge: None });
                    wake();
                    if !answers.closing.swap(true, Ordering::Relaxed) {
                        answers.close_with(frame::close_payload(code, &reason));
                    }
                    let quiet = input.is_empty() && ends_quietly(&mut io).await;
                    return Ok(if quiet {
                        Incoming::Closed { code: code.unwrap_or(1005), reason, clean: true, failed: false }
                    } else {
                        Incoming::failure()
                    });
                }
                Err(violation) => {
                    if !answers.closing.swap(true, Ordering::Relaxed) {
                        let (code, reason) = violation.close();
                        answers.close_with(frame::close_payload(Some(code), reason));
                    }
                    return Ok(Incoming::failure());
                }
            };
            let paid = std::mem::replace(&mut charge, Charge::none(budget));
            // Once the page has closed it, it hears no more messages.
            if answers.closing.load(Ordering::Relaxed) {
                continue;
            }
            let kib = (paid.bytes / 1024 + 1).min(QUEUE_KIB) as u32;
            let room = match room.clone().try_acquire_many_owned(kib) {
                Ok(room) => room,
                Err(_) => {
                    // Full: the page must take some before this goes on.
                    wake();
                    room.clone().acquire_many_owned(kib).await.map_err(|_| Gone)?
                }
            };
            items.send(Queued { item, _room: Some(room), _charge: Some(paid) }).map_err(|_| Gone)?;
        }
        if !items.is_closed() {
            wake();
        }
        buffer.resize(CHUNK, 0);
        match io.read(&mut buffer).await {
            Ok(0) | Err(_) => return Ok(Incoming::lost()),
            Ok(n) => buffer.truncate(n),
        }
    }
}

/// After the server's Close: it closes the connection next, and has [`LINGER`] to do it. `false` when it
/// goes on talking.
async fn ends_quietly(io: &mut (impl AsyncRead + Unpin)) -> bool {
    match tokio::time::timeout(LINGER, io.read(&mut [0u8; 16])).await {
        Ok(Ok(n)) => n == 0,
        Ok(Err(_)) | Err(_) => true,
    }
}

async fn write_frames(
    mut io: impl AsyncWrite + Unpin,
    answers: &Answers,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    sent: &AtomicUsize,
    wake: &Arc<dyn Fn() + Send + Sync>,
) -> Written {
    loop {
        let close = answers.close.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(body) = close {
            return last_frame(&mut io, body, Written::Close).await;
        }
        let pong = answers.pong.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(body) = pong {
            if write_frame(&mut io, Opcode::Pong, body, |_| {}).await.is_err() {
                return Written::Failed;
            }
            continue;
        }
        let command = tokio::select! {
            biased;
            _ = answers.ready.notified() => continue,
            command = commands.recv() => command,
        };
        let told = |n| {
            // The page is woken once for what it has not yet read.
            if sent.fetch_add(n, Ordering::Relaxed) == 0 && n > 0 {
                wake();
            }
        };
        let done = match command {
            Some(Command::Text(text)) => write_frame(&mut io, Opcode::Text, text.into_bytes(), told).await,
            Some(Command::Binary(bytes)) => write_frame(&mut io, Opcode::Binary, bytes, told).await,
            Some(Command::Close { code, reason }) => {
                answers.closing.store(true, Ordering::Relaxed);
                return last_frame(&mut io, frame::close_payload(code, &reason), Written::Close).await;
            }
            None => {
                answers.closing.store(true, Ordering::Relaxed);
                let how = last_frame(&mut io, frame::close_payload(Some(1001), ""), Written::GoingAway).await;
                let _ = io.shutdown().await;
                return how;
            }
        };
        if done.is_err() {
            return Written::Failed;
        }
    }
}

/// A Close frame. The connection stays open: the server closes it.
async fn last_frame(io: &mut (impl AsyncWrite + Unpin), body: Vec<u8>, how: Written) -> Written {
    match write_frame(io, Opcode::Close, body, |_| {}).await {
        Ok(()) => how,
        Err(_) => Written::Failed,
    }
}

async fn write_frame(io: &mut (impl AsyncWrite + Unpin), opcode: Opcode, mut payload: Vec<u8>, sent: impl Fn(usize)) -> Result<(), HttpError> {
    let key = random::<4>()?;
    let mut out = frame::client_header(opcode, payload.len(), key);
    frame::mask(&mut payload, key, 0);
    // The header leaves with the start of its payload.
    let first = payload.len().min(CHUNK);
    out.extend_from_slice(&payload[..first]);
    io.write_all(&out).await?;
    sent(first);
    for chunk in payload[first..].chunks(CHUNK) {
        io.write_all(chunk).await?;
        sent(chunk.len());
    }
    io.flush().await?;
    Ok(())
}
