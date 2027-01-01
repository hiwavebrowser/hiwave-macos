//! An HTTP/2 connection in the pool: whether it still lives, and which requests may be sent again
//! (docs/NETWORK_RUNTIME.md, "Dead connections").

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use h2::client::{Connection, SendRequest};
use http::Method;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::pool::{ConnectionPool, PoolKey};
use crate::{HttpError, H2_INITIAL_CONNECTION_WINDOW, H2_INITIAL_STREAM_WINDOW};

/// A moment in the past. The clock for time limits stands still while the computer sleeps, and a
/// connection does not outlast a long sleep, so the time of day is asked too.
#[derive(Clone, Copy)]
pub(crate) struct Moment {
    awake: Instant,
    of_day: SystemTime,
}

impl Moment {
    pub(crate) fn now() -> Self {
        Self { awake: Instant::now(), of_day: SystemTime::now() }
    }

    /// How long ago, with any sleep. Too much if the time of day was set forward: that costs a connection.
    pub(crate) fn ago(&self) -> Duration {
        self.awake.elapsed().max(self.of_day.elapsed().unwrap_or_default())
    }

    /// The older of two is the smaller.
    pub(crate) fn order(&self) -> Instant {
        self.awake
    }
}

/// When a byte last came in on a connection.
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

    /// For how long nothing came in, while the computer was awake.
    fn silence(&self) -> Duration {
        self.last().awake.elapsed()
    }

    /// The same, with any sleep.
    pub(crate) fn age(&self) -> Duration {
        self.last().ago()
    }

    /// As if the computer had slept since.
    #[cfg(test)]
    pub(crate) fn sleep(&self, time: Duration) {
        self.last().of_day -= time;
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
        Self { after: Duration::from_secs(10), within: Duration::from_secs(5) }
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
}

impl Line {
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
        Self { sender, line: Arc::new(Line { pulse, asked: Notify::new(), check, waiting: AtomicU32::new(0) }) }
    }

    /// Before a request: after a long silence the connection is asked whether it lives.
    pub(crate) fn about_to_send(&self) {
        if self.line.pulse.age() >= self.line.check.after {
            self.line.asked.notify_one();
        }
    }
}

/// Runs a connection until it ends, or until it does not answer a PING. Ending it here ends every request
/// still on it.
pub(crate) async fn drive<S>(mut connection: Connection<S, Bytes>, line: Arc<Line>)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut pings = connection.ping_pong();
    loop {
        tokio::select! {
            _ = &mut connection => return,
            _ = line.asked.notified() => {}
        }
        connection.set_target_window_size(line.window());
        let Some(pings) = pings.as_mut().filter(|_| line.pulse.age() >= line.check.after) else {
            continue;
        };
        tokio::select! {
            _ = &mut connection => return,
            pong = tokio::time::timeout(line.check.within, pings.ping(h2::Ping::opaque())) => {
                // Any byte is a sign of life, not the answer alone.
                if pong.is_err() && line.pulse.silence() >= line.check.within {
                    tracing::debug!("an HTTP/2 connection did not answer and is closed");
                    return;
                }
            }
        }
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
