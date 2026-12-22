//! The page's downloads in the app: where they go, and what the Downloads list says about them.

use std::sync::{Arc, Mutex};

use rustkit_engine::download::DownloadEvent;
use rustkit_engine::PageDownload;
use tao::event_loop::EventLoopProxy;
use tracing::warn;

use crate::state::{AppState, DownloadEnd};
use crate::UserEvent;

/// Save `file` in the download directory. What becomes of it comes back as [`UserEvent::Download`].
pub(crate) fn save(file: PageDownload, state: &Arc<Mutex<AppState>>, proxy: &EventLoopProxy<UserEvent>) {
    let dir = state.lock().unwrap_or_else(|e| e.into_inner()).config.download_dir.clone();
    let proxy = Mutex::new(proxy.clone());
    file.start(
        dir,
        Arc::new(move |event| {
            let _ = proxy.lock().unwrap_or_else(|e| e.into_inner()).send_event(UserEvent::Download(event));
        }),
    );
}

/// Write `event` into the Downloads list.
pub(crate) fn note(state: &Arc<Mutex<AppState>>, event: DownloadEvent) {
    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
    match event {
        DownloadEvent::Started { id, url, path } => state.download_started(id.raw(), url.as_str(), &path),
        DownloadEvent::Progress { id, received, total } => return state.download_progress(id.raw(), received, total),
        DownloadEvent::Completed { id, path } => state.download_ended(id.raw(), DownloadEnd::Completed(path)),
        DownloadEvent::Cancelled { id } => state.download_ended(id.raw(), DownloadEnd::Cancelled),
        DownloadEvent::Failed { id, url, name, error } => {
            state.download_failed(id.raw(), url.as_str(), &name, error);
        }
    }
    if let Err(error) = state.save_workspace_state() {
        warn!(%error, "The Downloads list was not saved");
    }
}
