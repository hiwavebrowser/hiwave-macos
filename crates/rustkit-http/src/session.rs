//! An HTTP/2 connection in the pool: whether it still lives, and which requests may be sent again
//! (docs/NETWORK_RUNTIME.md, "Dead connections").

use std::future::{poll_fn, Future};
use std::pin::{pin, Pin};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::Poll;
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use futures::future::{BoxFuture, FutureExt};
use h2::client::{Connection, SendRequest};
use h2::PingPong;
use http::Method;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::pool::{ConnectionPool, PoolKey};
use crate::{HttpError, H2_INITIAL_CONNECTION_WINDOW, H2_INITIAL_STREAM_WINDOW};

/// A moment in the past. The clock for time limits stands still while the computer sleeps, and a
/// connection does not outlast a long sleep, so the time of day is asked too. The larger answer counts:
/// set back, the time of day makes nothing look fresh; set ahead, it makes a connection look old once.
#[derive(Clone, Copy)]
pub(crate) struct Moment {
    awake: Instant,
    of_day: SystemTime,
}

impl Moment {
    pub(crate) fn now() -> Self {
        Self { awake: Instant::now(), of_day: SystemTime::now() }
    }

    /// How long ago, with any sleep.
    pub(crate) fn ago(&self) -> Duration {
        self.awake.elapsed().max(self.of_day.elapsed().unwrap_or_default())
    }

    /// The older of two is the smaller.
    pub(crate) fn order(&self) -> Instant {
        self.awake
    }
}

/// When the other side of a connection was last heard of: a byte came in, or a socket that was full took
/// bytes again, because the other side's system had acknowledged some. (Its program need not have read them.)
pub(crate) struct Pulse(Mutex<Moment>);

impl Pulse {
    pub(crate) fn new() -> Self {
        Self(Mutex::new(Moment::now()))
    }

    fn last(&self) -> MutexGuard<'_, Moment> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn beat(&self) {
        *self.last() = Moment::now();
    }

    /// For how long nothing was heard, while the computer was awake.
    fn silence(&self) -> Duration {
        self.last().awake.elapsed()
    }

    fn beats_since(&self, time: Instant) -> bool {
        self.last().awake > time
    }

    /// The same as [`Self::silence`], with any sleep.
    pub(crate) fn age(&self) -> Duration {
        self.last().ago()
    }

    /// As if the time of day had been set ahead since, or back.
    #[cfg(test)]
    pub(crate) fn time_of_day(&self, ahead: bool, by: Duration) {
        let mut last = self.last();
        last.of_day = if ahead { last.of_day - by } else { last.of_day + by };
    }
}

/// When a connection is asked whether it lives, and how soon it must answer.
#[derive(Clone, Copy)]
pub(crate) struct Check {
    /// A request after this much silence comes with a PING, as in Chrome.
    pub(crate) after: Duration,
    /// Nothing at all within this time, and the connection is closed.
    pub(crate) within: Duration,
}

impl Default for Check {
    fn default() -> Self {
        Self { after: Duration::from_secs(10), within: Duration::from_secs(10) }
    }
}

/// At most this many waiting sinks are made up for on one connection: the bytes of each are kept.
const WAITING_MAX: u32 = 16;

/// One connection, whichever origin it is for.
pub(crate) struct Line {
    pub(crate) pulse: Arc<Pulse>,
    /// Wakes [`drive`].
    asked: Notify,
    check: Check,
    /// Answers whose sink waits before it takes them ([`Line::waiting`]).
    waiting: AtomicU32,
    ended: AtomicBool,
    /// Wakes those who wait in [`Line::about_to_send`]: the connection lives, or has ended.
    settled: Notify,
}

impl Line {
    /// Before a request: after a long silence the connection is asked whether it lives. A request that
    /// changes something waits for that, so that it is not written to a dead connection.
    pub(crate) async fn about_to_send(&self, method: &Method) -> Result<(), Failed> {
        if self.pulse.age() < self.check.after {
            return Ok(());
        }
        let mut settled = pin!(self.settled.notified());
        settled.as_mut().enable();
        self.asked.notify_one();
        if changes_nothing(method) {
            return Ok(());
        }
        if !self.ended.load(Ordering::SeqCst) {
            settled.await;
        }
        if self.ended.load(Ordering::SeqCst) {
            let error = HttpError::ConnectionFailed("the connection had ended".into());
            return Err(Failed { error, how: How::NotSent });
        }
        Ok(())
    }

    /// The connection is gone, and out of the pool.
    fn end(&self) {
        self.ended.store(true, Ordering::SeqCst);
        self.settled.notify_waiters();
    }

    /// While this is held, one stream may be full and not count: the connection's window is larger by a
    /// stream's, so the others go on.
    pub(crate) fn waiting(&self) -> Waiting<'_> {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        self.asked.notify_one();
        Waiting(self)
    }

    fn window(&self) -> u32 {
        H2_INITIAL_CONNECTION_WINDOW + self.waiting.load(Ordering::SeqCst).min(WAITING_MAX) * H2_INITIAL_STREAM_WINDOW
    }
}

pub(crate) struct Waiting<'a>(&'a Line);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.waiting.fetch_sub(1, Ordering::SeqCst);
        self.0.asked.notify_one();
    }
}

#[derive(Clone)]
pub(crate) struct Session {
    pub(crate) sender: SendRequest<Bytes>,
    pub(crate) line: Arc<Line>,
}

impl Session {
    pub(crate) fn new(sender: SendRequest<Bytes>, pulse: Arc<Pulse>, check: Check) -> Self {
        let line = Line {
            pulse,
            asked: Notify::new(),
            check,
            waiting: AtomicU32::new(0),
            ended: AtomicBool::new(false),
            settled: Notify::new(),
        };
        Self { sender, line: Arc::new(line) }
    }
}

/// A connection's PING. h2 has one at a time, and takes no other before it was told of the answer, which may
/// come late or never.
enum Pings {
    Free(PingPong),
    UnderWay(BoxFuture<'static, PingPong>),
    /// The connection has none to give.
    Gone,
}

impl Pings {
    /// Gives the connection a PING to send, unless one is without its answer still. Nobody waits for the answer
    /// here: it is heard as every byte is.
    fn ask(&mut self) {
        if let Pings::UnderWay(answer) = self {
            match answer.now_or_never() {
                Some(pings) => *self = Pings::Free(pings),
                None => return,
            }
        }
        if let Pings::Free(mut pings) = std::mem::replace(self, Pings::Gone) {
            let mut answer: BoxFuture<'static, PingPong> = Box::pin(async move {
                let _ = pings.ping(h2::Ping::opaque()).await;
                pings
            });
            // Asked once, which gives it away.
            *self = match (&mut answer).now_or_never() {
                Some(pings) => Pings::Free(pings),
                None => Pings::UnderWay(answer),
            };
        }
    }
}

/// Runs a connection until it ends, or until nothing is heard after a PING. Ending it here ends every
/// request still on it.
pub(crate) async fn drive<S>(mut connection: Connection<S, Bytes>, line: &Line)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut pings = connection.ping_pong().map_or(Pings::Gone, Pings::Free);
    loop {
        tokio::select! {
            _ = &mut connection => return,
            _ = line.asked.notified() => {}
        }
        connection.set_target_window_size(line.window());
        if line.pulse.age() >= line.check.after {
            let asked = Instant::now();
            pings.ask();
            // Whatever is heard first is the sign of life, be it the answer to the PING or not. The connection is what
            // reads and writes, so that is known when it has been polled.
            let heard = poll_fn(|cx| match Pin::new(&mut connection).poll(cx) {
                Poll::Ready(_) => Poll::Ready(false),
                Poll::Pending if line.pulse.beats_since(asked) => Poll::Ready(true),
                Poll::Pending => Poll::Pending,
            });
            let alive = tokio::time::timeout(line.check.within, heard).await.unwrap_or(false);
            if !alive {
                tracing::debug!("an HTTP/2 connection ended or did not answer, and is closed");
                return;
            }
        }
        line.settled.notify_waiters();
    }
}

/// Takes the connection of a request out of the pool if the request waited as long as it may and nothing
/// came in for about as long, on any stream. A request that is cancelled early says nothing about the connection.
pub(crate) struct Watch<'a> {
    pool: &'a ConnectionPool,
    key: &'a PoolKey,
    line: Arc<Line>,
    limit: Duration,
    since: Instant,
}

impl<'a> Watch<'a> {
    pub(crate) fn new(pool: &'a ConnectionPool, key: &'a PoolKey, line: Arc<Line>, limit: Duration) -> Self {
        Self { pool, key, line, limit, since: Instant::now() }
    }
}

impl Drop for Watch<'_> {
    fn drop(&mut self) {
        // A little less than the limit: its clock began before this one, and a late byte may have come.
        let long = self.limit * 9 / 10;
        if self.since.elapsed() >= long && self.line.pulse.silence() >= long {
            self.pool.remove_h2(self.key, &self.line);
        }
    }
}

/// Held by what drives a connection: when that ends, by a panic too, the connection is out of the pool and
/// nobody waits for it.
pub(crate) struct Driven {
    pub(crate) pool: Arc<ConnectionPool>,
    pub(crate) key: PoolKey,
    pub(crate) line: Arc<Line>,
}

impl Drop for Driven {
    fn drop(&mut self) {
        self.pool.remove_h2(&self.key, &self.line);
        self.line.end();
    }
}

/// How a request over HTTP/2 failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum How {
    /// Its stream was never opened.
    NotSent,
    /// The server says it did not act on it: REFUSED_STREAM, or a GOAWAY whose last stream is before it.
    NotTaken,
    /// The connection ended, and nothing of an answer had come.
    Ended,
    Other,
}

#[derive(Debug)]
pub(crate) struct Failed {
    pub(crate) error: HttpError,
    pub(crate) how: How,
}

impl From<HttpError> for Failed {
    fn from(error: HttpError) -> Self {
        Self { error, how: How::Other }
    }
}

impl From<Failed> for HttpError {
    fn from(failed: Failed) -> Self {
        failed.error
    }
}

/// The connection is at its end, and this is no fault of one stream.
fn of_the_connection(error: &h2::Error) -> bool {
    error.is_io() || error.is_go_away()
}

impl Failed {
    /// Before the stream was opened.
    pub(crate) fn opening(what: &str, error: &h2::Error) -> Self {
        let how = if of_the_connection(error) { How::NotSent } else { How::Other };
        Self { error: HttpError::ConnectionFailed(format!("{what}: {error}")), how }
    }

    /// After it, and before the answer's head.
    pub(crate) fn waiting(error: h2::Error) -> Self {
        let refused = error.is_reset() && error.reason() == Some(h2::Reason::REFUSED_STREAM);
        let how = match () {
            // h2 gives a GOAWAY of the server's to the streams behind its last one only.
            _ if error.is_remote() && (refused || error.is_go_away()) => How::NotTaken,
            _ if of_the_connection(&error) => How::Ended,
            _ => How::Other,
        };
        Self { error: crate::h2_response_error(error), how }
    }

    /// Whether the request may be sent once more. `reused`: its connection had served others before.
    pub(crate) fn may_repeat(&self, method: &Method, reused: bool) -> bool {
        match self.how {
            How::NotSent | How::NotTaken => true,
            How::Ended => reused && changes_nothing(method),
            How::Other => false,
        }
    }
}

/// A method whose request may have reached the server and is sent again.
pub(crate) fn changes_nothing(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}
