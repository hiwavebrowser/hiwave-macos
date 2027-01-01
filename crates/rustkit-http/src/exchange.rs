//! One request and its answer on the wire: when a byte last moved, and the status once it is known.

use std::future::Future;
use std::io::{self, IoSlice};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;

use http::StatusCode;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::Instant;

use crate::session::Pulse;
use crate::HttpError;

tokio::task_local! {
    /// The exchange this task is in.
    static CURRENT: Arc<Progress>;
}

pub(crate) struct Progress {
    began: Instant,
    /// Milliseconds from `began` to the last byte.
    last: AtomicU64,
    status: OnceLock<StatusCode>,
    /// Since [`begin`]: whether a byte went to the socket, and whether the answer began.
    sent: AtomicBool,
    heard: AtomicBool,
}

impl Progress {
    pub(crate) fn new() -> Self {
        Self { began: Instant::now(), last: AtomicU64::new(0), status: OnceLock::new(), sent: AtomicBool::new(false), heard: AtomicBool::new(false) }
    }

    fn moved(&self) {
        self.last.store(self.began.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    /// The status, if the final response's headers came.
    pub(crate) fn status(&self) -> Option<StatusCode> {
        self.status.get().copied()
    }

    /// Runs `exchange`, and ends it once no byte has moved for `silence`.
    pub(crate) async fn limit<T>(
        self: Arc<Self>,
        silence: Duration,
        exchange: impl Future<Output = Result<T, HttpError>>,
    ) -> Result<T, HttpError> {
        let mut exchange = std::pin::pin!(CURRENT.scope(self.clone(), exchange));
        loop {
            let last = self.last.load(Ordering::Relaxed);
            let quiet = self.began.elapsed().saturating_sub(Duration::from_millis(last));
            match tokio::time::timeout(silence.saturating_sub(quiet), exchange.as_mut()).await {
                Ok(done) => return done,
                Err(_) if self.last.load(Ordering::Relaxed) == last => return Err(HttpError::Timeout),
                Err(_) => {}
            }
        }
    }
}

/// The final response's headers are there.
pub(crate) fn answered(status: StatusCode) {
    let _ = CURRENT.try_with(|progress| progress.status.set(status));
}

/// A request goes out on a connection that was open already.
pub(crate) fn begin() {
    let _ = CURRENT.try_with(|progress| {
        progress.sent.store(false, Ordering::Relaxed);
        progress.heard.store(false, Ordering::Relaxed);
    });
}

/// The first byte of the answer is there.
pub(crate) fn heard() {
    let _ = CURRENT.try_with(|progress| progress.heard.store(true, Ordering::Relaxed));
}

/// Since [`begin`], no byte was handed to the socket.
pub(crate) fn nothing_sent() -> bool {
    CURRENT.try_with(|progress| !progress.sent.load(Ordering::Relaxed)).unwrap_or(false)
}

/// Since [`begin`], nothing of an answer came.
pub(crate) fn nothing_heard() -> bool {
    CURRENT.try_with(|progress| !progress.heard.load(Ordering::Relaxed)).unwrap_or(false)
}

/// `work` as a part of this task's exchange, on whichever task it runs.
pub(crate) fn go_on<T>(work: impl Future<Output = T>) -> impl Future<Output = T> {
    let current = CURRENT.try_with(Arc::clone).ok();
    async move {
        match current {
            Some(progress) => CURRENT.scope(progress, work).await,
            None => work.await,
        }
    }
}

/// The exchange goes on.
pub(crate) fn moved() {
    let _ = CURRENT.try_with(|progress| progress.moved());
}

/// A connection that notes each byte that moves in whichever exchange is currently active on the
/// polling task. Because pooled HTTP/1.1 connections are reused across multiple requests, looking
/// up [`CURRENT`] dynamically ensures each new request's silence timer stays accurate without
/// retaining an earlier request's [`Progress`].
pub(crate) struct Connection {
    stream: TcpStream,
    pulse: Arc<Pulse>,
    /// The socket took no more, and has taken nothing since.
    full: bool,
}

impl Connection {
    pub(crate) fn new(stream: TcpStream) -> Self {
        moved();
        Self { stream, pulse: Arc::new(Pulse::new()), full: false }
    }

    pub(crate) fn pulse(&self) -> Arc<Pulse> {
        Arc::clone(&self.pulse)
    }

    pub(crate) fn set_nodelay(&self, nodelay: bool) -> io::Result<()> {
        self.stream.set_nodelay(nodelay)
    }

    fn wrote(&mut self, wrote: &Poll<io::Result<usize>>) {
        match wrote {
            // Without a budget tokio did not ask the socket.
            Poll::Pending => self.full |= tokio::task::coop::has_budget_remaining(),
            Poll::Ready(Ok(1..)) => {
                moved();
                let _ = CURRENT.try_with(|progress| progress.sent.store(true, Ordering::Relaxed));
                // Bytes a socket has room for say nothing of the other side; that it has room again does.
                if std::mem::take(&mut self.full) {
                    self.pulse.beat();
                }
            }
            Poll::Ready(_) => {}
        }
    }
}

impl AsyncRead for Connection {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let read = Pin::new(&mut self.stream).poll_read(cx, buf);
        if buf.filled().len() > before {
            moved();
            self.pulse.beat();
        }
        read
    }
}

impl AsyncWrite for Connection {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let wrote = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.wrote(&wrote);
        wrote
    }

    fn poll_write_vectored(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bufs: &[IoSlice<'_>]) -> Poll<io::Result<usize>> {
        let wrote = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        self.wrote(&wrote);
        wrote
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
