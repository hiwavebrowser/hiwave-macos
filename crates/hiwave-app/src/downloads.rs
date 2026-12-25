//! The page's downloads in the app: where they go, and what the Downloads list says about them.

use std::sync::{Arc, Mutex};

use hiwave_core::types::TabId;
use rustkit_engine::download::DownloadEvent;
use rustkit_engine::PageDownload;
use tao::event_loop::EventLoopProxy;
use tracing::warn;

use crate::state::{AppState, DownloadEnd, EmptiedTab};
use crate::{NavInitiator, UserEvent};

/// `file` came for `tab`. If the tab has no page now, what is to be done about it.
pub(crate) fn leave_emptied_tab(file: &PageDownload, tab: Option<u64>, state: &Arc<Mutex<AppState>>) -> Option<UserEvent> {
    let (asked, tab) = (file.navigation().filter(|_| file.leaves_no_page())?, TabId(tab?));
    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
    let emptied = state.empty_tab(tab, asked)?;
    if let Err(error) = state.save_workspace_state() {
        warn!(%error, "The tab's new address was not saved");
    }
    match emptied {
        EmptiedTab::Close { back_to } => {
            let back = back_to.map(|tab| format!("sendIpc('activate_tab', {{ id: '{}' }}); ", tab.0)).unwrap_or_default();
            Some(UserEvent::EvaluateScript(format!("{back}sendIpc('close_tab', {{ id: '{}' }});", tab.0)))
        }
        EmptiedTab::Blank { shown } => shown.then(|| UserEvent::Navigate(crate::NEW_TAB_URL.into(), NavInitiator::Browser)),
    }
}

/// Save `file`, asked for by `tab`'s page, in the download directory. What becomes of it comes back as
/// [`UserEvent::Download`].
pub(crate) fn save(file: PageDownload, tab: Option<u64>, state: &Arc<Mutex<AppState>>, proxy: &EventLoopProxy<UserEvent>) {
    if let Some(event) = leave_emptied_tab(&file, tab, state) {
        let _ = proxy.send_event(event);
    }
    let (dir, tab) = {
        let state = state.lock().unwrap_or_else(|e| e.into_inner());
        (state.config.download_dir.clone(), state.shell.get_active_tab().map(|tab| tab.id))
    };
    let by_user = file.by_user();
    let proxy = Mutex::new(proxy.clone());
    file.start(
        dir,
        Arc::new(move |event| {
            let _ = proxy.lock().unwrap_or_else(|e| e.into_inner()).send_event(UserEvent::Download { event, tab, by_user });
        }),
    );
}

/// Write `event` into the Downloads list. The URL to go to instead, for a link that led to another
/// origin, if `tab`, whose page asked, is still the one shown.
pub(crate) fn note(state: &Arc<Mutex<AppState>>, event: DownloadEvent, tab: Option<TabId>) -> Option<String> {
    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
    match event {
        DownloadEvent::Started { id, url, path } => state.download_started(id.raw(), url.as_str(), &path),
        DownloadEvent::Progress { id, received, total } => {
            state.download_progress(id.raw(), received, total);
            return None;
        }
        DownloadEvent::Completed { id, path } => state.download_ended(id.raw(), DownloadEnd::Completed(path)),
        DownloadEvent::Cancelled { id } => state.download_ended(id.raw(), DownloadEnd::Cancelled),
        DownloadEvent::Elsewhere { url, .. } => {
            let shown = state.shell.get_active_tab().map(|tab| tab.id);
            return (shown == tab).then(|| url.into());
        }
        DownloadEvent::Failed { id, url, name, error } => {
            state.download_failed(id.raw(), url.as_str(), &name, error);
        }
    }
    if let Err(error) = state.save_workspace_state() {
        warn!(%error, "The Downloads list was not saved");
    }
    None
}
