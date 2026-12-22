//! The page's downloads in the app: where they go, and what the Downloads list says about them.

use std::sync::{Arc, Mutex};

use rustkit_engine::download::DownloadEvent;
use rustkit_engine::PageDownload;
use tao::event_loop::EventLoopProxy;
use tracing::warn;

use crate::state::{AppState, DownloadEnd};
use crate::{NavInitiator, UserEvent};

/// Save `file` in the download directory. What becomes of it comes back as [`UserEvent::Download`].
pub(crate) fn save(file: PageDownload, state: &Arc<Mutex<AppState>>, proxy: &EventLoopProxy<UserEvent>) {
    if let Some(asked) = file.navigation() {
        let emptied = state.lock().unwrap_or_else(|e| e.into_inner()).take_emptied_tab(asked);
        if let Some((opener, tab)) = emptied {
            // As Chrome does: back to the page with the link, and the tab opened for the file goes.
            let script = format!("sendIpc('activate_tab', {{ id: '{}' }}); sendIpc('close_tab', {{ id: '{}' }});", opener.0, tab.0);
            let _ = proxy.send_event(UserEvent::EvaluateScript(script));
        }
    }
    let shown = |state: &Mutex<AppState>| {
        let state = state.lock().unwrap_or_else(|e| e.into_inner());
        (state.config.download_dir.clone(), state.shell.get_active_tab().map(|tab| tab.id))
    };
    let (dir, tab) = shown(state);
    let (state, proxy) = (Arc::clone(state), Mutex::new(proxy.clone()));
    file.start(
        dir,
        Arc::new(move |event| {
            let event = match event {
                // The page that asked goes there, if its tab is still the one shown.
                DownloadEvent::Elsewhere { url, .. } if shown(&state).1 == tab => UserEvent::Navigate(url.into(), NavInitiator::Page),
                DownloadEvent::Elsewhere { .. } => return,
                event => UserEvent::Download(event),
            };
            let _ = proxy.lock().unwrap_or_else(|e| e.into_inner()).send_event(event);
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
        DownloadEvent::Elsewhere { .. } => return,
        DownloadEvent::Failed { id, url, name, error } => {
            state.download_failed(id.raw(), url.as_str(), &name, error);
        }
    }
    if let Err(error) = state.save_workspace_state() {
        warn!(%error, "The Downloads list was not saved");
    }
}
