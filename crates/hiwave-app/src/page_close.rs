//! WINDOW-CLOSE: a page's `window.close()` closes its tab where Chrome 148 lets it: a tab a
//! page opened, or one whose history has a single entry
//! (`tools/parity_oracle/window_close_cases.json`). Unlike Chrome, a page never closes the
//! window: its last tab stays.
//!
//! Each turn the app tells every live view what its tab may do ([`turn`]); the page decides at
//! once (`window.closed`), and the app checks again here before it closes anything.

use std::sync::{Arc, Mutex};

use hiwave_core::types::TabId;
use tracing::info;

use crate::state::AppState;
use crate::webview_rustkit::RustKitView;

/// Chrome 148's console line for a tab its page may not close.
pub(crate) const REFUSED: &str = "Scripts may close only the windows that were opened by them.";
/// The console line when the tab is the window's last.
pub(crate) const LAST_TAB: &str = "Scripts may not close the window's last tab.";
/// The console line when the person locked the tab.
pub(crate) const LOCKED: &str = "Scripts may not close a locked tab.";

/// What becomes of `tab` once its page asked to close it, the page having had `rights`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// The chrome closes it with this script (selecting its opener first when it is shown).
    Close(String),
    /// It stays; the page's console is told why.
    Keep(&'static str),
}

pub(crate) fn answer(state: &Arc<Mutex<AppState>>, tab: TabId, rights: rustkit_engine::CloseRights) -> Answer {
    // The page decided with what it was last told; the tab may have moved on since.
    if !rights.opened_by_page && !rights.one_document {
        return Answer::Keep(REFUSED);
    }
    let state = state.lock().unwrap_or_else(|e| e.into_inner());
    let Some(info) = state.shell.get_tab(tab) else {
        return Answer::Keep(REFUSED);
    };
    // The person's lock holds against a page as against "Close other tabs".
    if info.locked {
        return Answer::Keep(LOCKED);
    }
    if state.shell.list_tabs(Some(info.workspace_id)).len() <= 1 {
        return Answer::Keep(LAST_TAB);
    }
    // Chrome shows the opener again when the tab it opened closes while shown.
    let back = state.opened_from.get(&tab).copied().filter(|from| state.shell.get_tab(*from).is_some());
    let back = back
        .map(|from| format!("if (t && t.classList.contains('active')) sendIpc('activate_tab', {{ id: '{}' }}); ", from.0))
        .unwrap_or_default();
    // The chrome runs it later: by then the person may have shown another tab. The strip holds the
    // shown workspace's tabs only; closing a tab already gone does nothing.
    Answer::Close(format!(
        "(function () {{ var t = document.querySelector('.tab[data-id=\"{id}\"]'); {back}sendIpc('close_tab', {{ id: '{id}' }}); }})();",
        id = tab.0
    ))
}

/// One turn of `view`, which shows `tab`: the page hears what the tab may do, and a close it
/// asked for is answered. The chrome script that closes the tab, if it closes.
pub(crate) fn turn(view: &RustKitView, tab: Option<u64>, state: &Arc<Mutex<AppState>>) -> Option<String> {
    let tab = TabId(tab?);
    // Taken first: the events it harvests may bring the tab a new history entry.
    let asked = view.take_close_request();
    let opened_by_page = state.lock().is_ok_and(|s| s.opened_by_page.contains(&tab));
    let rights = view.set_close_rights(opened_by_page);
    if !asked {
        return None;
    }
    match answer(state, tab, rights) {
        Answer::Close(script) => {
            info!(?tab, opened_by_page = rights.opened_by_page, "Page closed its tab");
            Some(script)
        }
        Answer::Keep(why) => {
            info!(?tab, why, "Page asked to close its tab: kept");
            view.close_refused(why);
            None
        }
    }
}
