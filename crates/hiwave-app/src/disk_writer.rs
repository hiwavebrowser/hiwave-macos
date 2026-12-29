//! Coalesced background atomic file writer for application state persistence.
//!
//! Moves `fs::File::sync_all()` off the AppKit main thread during tab switches,
//! title updates, and visit history saves. Latest write per path wins; opt-in
//! via [`enable_async_persistence`] so synchronous unit tests keep immediate
//! disk visibility.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::state::write_atomic;

struct DiskWriter {
    state: Arc<(Mutex<DiskWriterState>, Condvar)>,
}

#[derive(Default)]
struct DiskWriterState {
    pending: HashMap<PathBuf, Vec<u8>>,
    writing: bool,
}

static ASYNC_DISK_WRITER: OnceLock<Option<DiskWriter>> = OnceLock::new();

/// Enable off-main-thread coalesced persistence for workspace state and visit history.
pub(crate) fn enable_async_persistence() {
    let _ = ASYNC_DISK_WRITER.get_or_init(|| {
        let state = Arc::new((Mutex::new(DiskWriterState::default()), Condvar::new()));
        let worker_state = Arc::clone(&state);
        let spawned = std::thread::Builder::new()
            .name("hiwave-state-io".into())
            .spawn(move || loop {
                let batch: Vec<(PathBuf, Vec<u8>)> = {
                    let (lock, cv) = &*worker_state;
                    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                    while guard.pending.is_empty() {
                        guard = cv.wait(guard).unwrap_or_else(|e| e.into_inner());
                    }
                    guard.writing = true;
                    guard.pending.drain().collect()
                };
                for (path, data) in batch {
                    if let Err(err) = write_atomic(&path, &data) {
                        tracing::error!(path = %path.display(), %err, "Background state save failed");
                    }
                }
                let (lock, cv) = &*worker_state;
                let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                guard.writing = false;
                if guard.pending.is_empty() {
                    cv.notify_all();
                }
            });
        match spawned {
            Ok(_) => Some(DiskWriter { state }),
            Err(err) => {
                tracing::warn!(%err, "Failed to spawn background state writer; keeping synchronous saves");
                None
            }
        }
    });
}

/// Wait up to `2 s` for any queued background state writes to complete (called on app exit).
pub(crate) fn flush_persistence_on_exit() {
    let Some(Some(writer)) = ASYNC_DISK_WRITER.get() else {
        return;
    };
    let (lock, cv) = &*writer.state;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    while !guard.pending.is_empty() || guard.writing {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        let (next, _) = cv.wait_timeout(guard, left).unwrap_or_else(|e| e.into_inner());
        guard = next;
    }
}

/// Write `data` atomically on the background writer if enabled, else synchronously.
pub(crate) fn write_atomic_bg(path: &Path, data: Vec<u8>) -> std::io::Result<()> {
    if let Some(Some(writer)) = ASYNC_DISK_WRITER.get() {
        let (lock, cv) = &*writer.state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.pending.insert(path.to_path_buf(), data);
        cv.notify_one();
        Ok(())
    } else {
        write_atomic(path, &data)
    }
}
