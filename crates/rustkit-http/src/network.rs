//! The process's network runtime. Connections belong to it, and a request runs on it from connecting to
//! the last byte of its answer, so both go on while the thread that asked runs a script, or has ended
//! (docs/NETWORK_RUNTIME.md).

use std::future::Future;
use std::sync::OnceLock;

use futures::future::BoxFuture;
use tokio::runtime::{Builder, Handle, Runtime};
use tokio::task::JoinHandle;
use tracing::instrument::WithSubscriber;

use crate::{exchange, HttpError};

/// Two to four threads, as the machine has cores: unpacking one large body must not hold up the rest.
fn workers() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 4))
}

/// Made on first use and never ended: what is under way ends with the process. `None` when it cannot be
/// made; requests then run where they are asked for.
pub fn runtime() -> Option<&'static Handle> {
    static NET: OnceLock<Option<Runtime>> = OnceLock::new();
    NET.get_or_init(|| {
        Builder::new_multi_thread()
            .worker_threads(workers())
            .thread_name("rustkit-net")
            .enable_all()
            .build()
            .map_err(|e| tracing::warn!(error = %e, "network runtime not built; requests run on their callers' threads"))
            .ok()
    })
    .as_ref()
    .map(Runtime::handle)
}

/// Whether this code runs on `net`.
fn is_here(net: &Handle) -> bool {
    Handle::try_current().is_ok_and(|here| here.id() == net.id())
}

/// Runs `work` on the network runtime and waits for what it returns. Dropping the wait ends the work at
/// once. A panic in it goes on in the caller, as if the work had run there.
///
/// What the work reads of the caller's thread or task is handed over here, and nowhere else: the exchange
/// it is part of, the log's subscriber, and in tests the override of the platform roots.
///
/// The work is boxed here, before anyone waits: a future that has it inside is as large as it, and so is each that
/// has that one inside, up to the engine's.
pub(crate) fn run<T: Send + 'static>(
    work: impl Future<Output = Result<T, HttpError>> + Send + 'static,
) -> impl Future<Output = Result<T, HttpError>> + Send {
    let work: BoxFuture<'static, Result<T, HttpError>> = Box::pin(work);
    async move {
        let Some(net) = runtime().filter(|net| !is_here(net)) else {
            return work.await;
        };
        let work = exchange::go_on(work);
        #[cfg(any(test, feature = "test-hooks"))]
        let work = ROOTS.scope(crate::roots_override(), work);
        let mut task = Task(net.spawn(work.with_current_subscriber()));
        match (&mut task.0).await {
            Ok(done) => done,
            Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
            Err(_) => Err(HttpError::ConnectionFailed("the network runtime ended".into())),
        }
    }
}

/// Aborted when whoever waits for it goes.
struct Task<T>(JoinHandle<T>);

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(any(test, feature = "test-hooks"))]
tokio::task_local! {
    /// The override the caller's thread had.
    static ROOTS: crate::RootsOverride;
}

/// The override handed over to this work, or that of this thread. A network thread has none of its own
/// and is not asked.
#[cfg(any(test, feature = "test-hooks"))]
pub(crate) fn roots_or(of_this_thread: impl FnOnce() -> crate::RootsOverride) -> crate::RootsOverride {
    ROOTS.try_with(Clone::clone).unwrap_or_else(|_| match runtime() {
        Some(net) if is_here(net) => None,
        _ => of_this_thread(),
    })
}
