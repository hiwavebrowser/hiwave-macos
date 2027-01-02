//! Lifecycle helpers for clearing the content view when the last tab closes and
//! synchronizing the active tab across every tab-removal path (V1.8.1 Phase 2).

use std::sync::{Arc, Mutex};

use crate::content_webview_trait::ContentWebViewOps;
use crate::state::AppState;
use crate::{ChromeUi, UserEvent};

/// Snapshot the currently active tab before a state mutation that may close, shelve,
/// move, or delete tabs.
pub(crate) fn current_active_tab(
    state: &Arc<Mutex<AppState>>,
) -> Option<hiwave_core::types::TabId> {
    state
        .lock()
        .ok()
        .and_then(|s| s.shell.get_active_tab().map(|t| t.id))
}

/// Compare the active tab before and after a mutation. When the active tab changed
/// (or the last tab was closed), update `tab_to_show` and return the event needed to
/// sync the content view (`ShowSelectedTab` or `ClearContent`).
pub(crate) fn active_tab_change_event(
    state: &Arc<Mutex<AppState>>,
    before: Option<hiwave_core::types::TabId>,
) -> Option<UserEvent> {
    let mut s = state.lock().ok()?;
    let after = s.shell.get_active_tab().map(|t| t.id);
    if after == before {
        return None;
    }
    s.tab_to_show = after;
    Some(match after {
        Some(id) => UserEvent::ShowSelectedTab(id.0),
        None => UserEvent::ClearContent,
    })
}

/// `UserEvent::ClearContent`: unload the content view to a clean blank surface and reset the
/// chrome's URL, title, and loading indicators. `content` is the view all tabs share; with a view
/// per tab an empty one is on screen already (`TabViews::clear_active`). Whether it did: a tab opened
/// since the event was sent keeps its page.
pub(crate) fn clear_content_view(
    state: &Arc<Mutex<AppState>>,
    content: Option<&impl ContentWebViewOps>,
    chrome: &impl ChromeUi,
) -> bool {
    if current_active_tab(state).is_some() {
        return false;
    }
    if let Some(content) = content {
        content.unload_to_blank();
    }
    chrome.send_state("url", "\"\"".to_string());
    chrome.send_state("title", "\"\"".to_string());
    chrome.send_state("loading", "false".to_string());
    true
}

/// Where the chrome's IPC sends its events: the event loop, or a test's list.
pub(crate) trait EventSender {
    fn send_event(&self, event: UserEvent) -> bool;
}

impl EventSender for tao::event_loop::EventLoopProxy<UserEvent> {
    fn send_event(&self, event: UserEvent) -> bool {
        tao::event_loop::EventLoopProxy::send_event(self, event).is_ok()
    }
}

/// Run an IPC command that may close/move/shelve tabs or delete a workspace, answer with its response,
/// emit `sync_events`, and if the active tab changed (or the last tab closed), emit
/// `ShowSelectedTab` or `ClearContent`.
pub(crate) fn run_tab_mutation_ipc(
    state: &Arc<Mutex<AppState>>,
    proxy: &impl EventSender,
    label: &str,
    body: &str,
    msg: crate::ipc::IpcMessage,
    sync_events: &[UserEvent],
) -> crate::ipc::IpcResponse {
    let before = current_active_tab(state);
    let response = crate::ipc::commands::handle_message(state, msg);
    tracing::info!("{label}: {}", crate::ipc_log_shape(body, &response));
    for ev in sync_events {
        let _ = proxy.send_event(ev.clone());
    }
    if let Some(ev) = active_tab_change_event(state, before) {
        let _ = proxy.send_event(ev);
    }
    response
}

/// After a change to the list of blocked sites: the list again, and the notice that it could not be saved, or its end.
pub(crate) fn blocklist_events(state: &Arc<Mutex<AppState>>) -> [UserEvent; 2] {
    let unsaved = state.lock().is_ok_and(|s| s.user_blocklist.unsaved);
    let notice = format!("hiwaveChrome.showBlocklistUnsaved({unsaved});");
    [UserEvent::SyncBlocklist, UserEvent::EvaluateScript(notice)]
}

/// Import an export from the settings page, whose tabs may take the shown one's place: what the page is
/// answered. The new tabs have new ids (`TabId::new` counts up, and an export carries none).
pub(crate) fn import_state_data(
    state: &Arc<Mutex<AppState>>,
    proxy: &impl EventSender,
    data: String,
    replace: bool,
) -> serde_json::Value {
    let msg = crate::ipc::IpcMessage::ImportData { data, replace };
    let sync = [UserEvent::SyncWorkspaces, UserEvent::SyncTabs, crate::shelf_list_again()];
    let response = run_tab_mutation_ipc(state, proxy, "Import data response", r#"{"cmd":"import_data"}"#, msg, &sync);
    let mut answer = match response {
        crate::ipc::IpcResponse::Success { data } => data,
        crate::ipc::IpcResponse::Error { message } => serde_json::json!({ "error": message }),
    };
    answer["type"] = "import_data_result".into();
    answer
}

/// Auto-shelf expired tabs in Zen mode and return whether any tab was closed plus the
/// event (if any) needed to update the content view (`ShowSelectedTab` or `ClearContent`).
pub(crate) fn auto_shelf_expired_tabs(
    state_arc: &Arc<Mutex<AppState>>,
    shelf_days: u32,
) -> (bool, Option<UserEvent>) {
    let before = current_active_tab(state_arc);
    let mut closed_any = false;
    {
        let mut state = state_arc.lock().unwrap();
        let expired = state.shell.expired_tabs(None, shelf_days);
        for tab in expired {
            let workspace_name = state
                .shell
                .get_workspace(tab.workspace_id)
                .map(|ws| ws.name.clone())
                .unwrap_or_else(|| "Default".to_string());
            let shelf_item = crate::state::ShelfItem {
                id: format!(
                    "shelf-{}",
                    crate::state::AppState::current_timestamp_secs()
                ),
                url: tab.url.to_string(),
                title: tab.title.clone(),
                workspace: workspace_name.clone(),
                added_at: crate::state::AppState::current_timestamp_secs(),
            };
            state
                .shelves
                .entry(workspace_name)
                .or_default()
                .push(shelf_item);
            if state.close_tab(tab.id).is_ok() {
                closed_any = true;
            }
        }
    }
    let event = if closed_any {
        active_tab_change_event(state_arc, before)
    } else {
        None
    };
    (closed_any, event)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{AppConfig, AppState};
    use url::Url;

    fn fresh_app() -> (tempfile::TempDir, AppState) {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = AppConfig {
            data_dir: dir.path().to_path_buf(),
            ..Default::default()
        };
        let app = AppState::new(config).expect("AppState::new");
        (dir, app)
    }

    fn open_tab(state: &Arc<Mutex<AppState>>, url: &str) -> hiwave_core::types::TabId {
        let mut s = state.lock().unwrap();
        let ws = s.shell.get_active_workspace().unwrap().id;
        let info = hiwave_core::types::TabInfo {
            id: hiwave_core::types::TabId::new(),
            url: Url::parse(url).unwrap(),
            title: None,
            favicon: None,
            workspace_id: ws,
            suspended: false,
            loading: false,
            locked: false,
            last_visited: None,
        };
        let id = s.shell.create_tab(info).expect("create_tab");
        s.shell.set_active_tab(id).expect("set_active_tab");
        id
    }

    #[test]
    fn active_tab_change_event_emits_clear_content_when_last_tab_closes() {
        let (_dir, app) = fresh_app();
        let state = Arc::new(Mutex::new(app));
        let tab = open_tab(&state, "https://example.com");
        let before = current_active_tab(&state);
        assert_eq!(before, Some(tab));
        state.lock().unwrap().close_tab(tab).expect("close tab");
        assert!(matches!(
            active_tab_change_event(&state, before),
            Some(UserEvent::ClearContent)
        ));
    }

    #[test]
    fn active_tab_change_event_emits_show_selected_when_another_tab_takes_over() {
        let (_dir, app) = fresh_app();
        let state = Arc::new(Mutex::new(app));
        let first = open_tab(&state, "https://one.example");
        let second = open_tab(&state, "https://two.example");
        let before = current_active_tab(&state);
        assert_eq!(before, Some(second));
        state.lock().unwrap().close_tab(second).expect("close second");
        assert!(matches!(
            active_tab_change_event(&state, before),
            Some(UserEvent::ShowSelectedTab(id)) if id == first.0
        ));
    }

    #[test]
    fn active_tab_change_event_is_none_when_closing_background_tab() {
        let (_dir, app) = fresh_app();
        let state = Arc::new(Mutex::new(app));
        let first = open_tab(&state, "https://one.example");
        let second = open_tab(&state, "https://two.example");
        let before = current_active_tab(&state);
        assert_eq!(before, Some(second));
        state.lock().unwrap().close_tab(first).expect("close first");
        assert!(active_tab_change_event(&state, before).is_none());
    }

    /// The event is handled later than it is sent: a tab opened in between keeps its page and its title.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_late_clear_leaves_the_tab_opened_since_alone() {
        use crate::internal_nav_tests::{RecordingChrome, RecordingContent};
        let (_dir, app) = fresh_app();
        let state = Arc::new(Mutex::new(app));
        let (content, chrome) = (RecordingContent::default(), RecordingChrome::default());
        let last = open_tab(&state, "https://one.example");
        state.lock().unwrap().close_tab(last).expect("close");
        let opened = open_tab(&state, "https://two.example");
        assert!(!clear_content_view(&state, Some(&content), &chrome));
        assert!(content.loads.borrow().is_empty(), "{:?}", content.loads.borrow());
        assert!(chrome.scripts.borrow().is_empty(), "{:?}", chrome.scripts.borrow());
        state.lock().unwrap().close_tab(opened).expect("close");
        assert!(clear_content_view(&state, Some(&content), &chrome));
        assert_eq!(content.loads.borrow().as_slice(), ["unload"]);
        assert!(chrome.told_url());
    }
}
