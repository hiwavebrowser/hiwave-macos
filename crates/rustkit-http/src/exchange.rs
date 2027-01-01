//! One request and its answer on the wire: when a byte last moved, and the status once it is known.

use std::future::Future;
use std::io::{self, IoSlice};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;

use http::StatusCode;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::Instant;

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
}

impl Progress {
    pub(crate) fn new() -> Self {
        Self { began: Instant::now(), last: AtomicU64::new(0), status: OnceLock::new() }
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

/// Whether the active exchange has received response headers yet.
pub(crate) fn current_status() -> Option<StatusCode> {
    CURRENT.try_with(|progress| progress.status()).ok().flatten()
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
}

impl Connection {
    pub(crate) fn new(stream: TcpStream) -> Self {
        moved();
        Self { stream }
    }

    pub(crate) fn set_nodelay(&self, nodelay: bool) -> io::Result<()> {
        self.stream.set_nodelay(nodelay)
    }

    fn note(&self, bytes: usize) {
        if bytes > 0 {
            moved();
        }
    }
}

impl AsyncRead for Connection {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let read = Pin::new(&mut self.stream).poll_read(cx, buf);
        self.note(buf.filled().len() - before);
        read
    }
}

impl AsyncWrite for Connection {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let wrote = Pin::new(&mut self.stream).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = &wrote {
            self.note(*n);
        }
        wrote
    }

    fn poll_write_vectored(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bufs: &[IoSlice<'_>]) -> Poll<io::Result<usize>> {
        let wrote = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        if let Poll::Ready(Ok(n)) = &wrote {
            self.note(*n);
        }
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
