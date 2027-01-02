//! The address bar and the tab follow the page the view shows: what the page reports reaches its
//! own tab, and an address on its way (`AppState::pending_urls`) shows until its page is there or
//! something else ends it. `navigate_content` starts the loads. Tests: `window_page_tests`.

use std::sync::{Arc, Mutex};

use crate::content_webview_trait::ContentWebViewOps;
use crate::{AppState, ChromeUi};
#[cfg(target_os = "macos")]
use crate::{
    chrome_title, chrome_url, sync_shield_to_chrome, sync_tabs_to_chrome, sync_workspaces_to_chrome, tab_views, webview_rustkit,
    UserEvent,
};
#[cfg(target_os = "macos")]
use tracing::{error, info};

/// The page loaded next is the active tab's, and so is its `sessionStorage`
/// (#1839 R2): the content view is shared by every tab. Whether the view was
/// not this tab's until now; one that showed another tab's page is empty from
/// here.
pub(crate) fn claim_view(state: &Arc<Mutex<AppState>>, content: &impl ContentWebViewOps) -> bool {
    let tab = state.lock().ok().and_then(|s| s.shell.get_active_tab().map(|t| (t.id.0, s.opened_by_page.contains(&t.id))));
    let claimed = tab.is_some_and(|(tab, _)| content.set_storage_tab(tab));
    // WINDOW-CLOSE: the tab's close rights, before its load: its first script may call close().
    if let Some((_, opened_by_page)) = tab.filter(|_| claimed) {
        content.set_close_rights(opened_by_page);
    }
    claimed
}

/// `UserEvent::TabPageUpdate`: what `tab`'s page reported, in its tab and, when it is the
/// active one, in the chrome.
#[cfg(target_os = "macos")]
pub(crate) fn on_tab_page_update(state: &Arc<Mutex<AppState>>, chrome: &impl ChromeUi, tab: u64, updates: &webview_rustkit::ChromeUpdates) {
    let tab = hiwave_core::types::TabId(tab);
    let shown = state.lock().ok().and_then(|mut s| {
        if updates.settled {
            s.pending_urls.remove(&tab);
        }
        let changed = tab_views::apply_page_update(&mut s, tab, updates);
        // A page loaded at the same URL (a new tab's first, a reload) is a visit too.
        if updates.settled && updates.url.is_some() {
            let _ = s.touch_tab(tab);
            if !changed {
                if let Err(e) = s.save_workspace_state() {
                    error!("Failed to persist workspace state: {}", e);
                }
            }
        }
        s.shell.get_active_tab().filter(|t| t.id == tab).map(|t| s.shown_url(t))
    });
    if let Some(shown) = shown {
        if updates.url.is_some() || updates.settled {
            chrome_url(chrome, &shown);
            sync_shield_to_chrome(state, chrome);
        }
        if let Some(title) = updates.title.as_deref().filter(|t| !t.trim().is_empty()) {
            chrome_title(chrome, title);
        }
    }
    sync_tabs_to_chrome(state, chrome);
    sync_workspaces_to_chrome(state, chrome);
}

/// The page still on screen is used while another is on its way: the bar shows its own
/// address again. The load goes on.
#[cfg(target_os = "macos")]
pub(crate) fn show_document_url(state: &Arc<Mutex<AppState>>, chrome: &impl ChromeUi, tab: Option<u64>) {
    let Some(tab) = tab.map(hiwave_core::types::TabId) else { return };
    let url = state.lock().ok().and_then(|mut s| {
        s.pending_urls.remove(&tab)?;
        s.shell.get_active_tab().filter(|t| t.id == tab).map(|t| t.url.to_string())
    });
    if let Some(url) = url {
        chrome_url(chrome, &url);
        sync_tabs_to_chrome(state, chrome);
    }
}

/// Back, Forward or Reload as the event loop handles it; `step` starts the load and says whether
/// it did. That load is not the one an address on its way was for. Whether it started.
#[cfg(target_os = "macos")]
pub(crate) fn on_history_step(
    state: &Arc<Mutex<AppState>>,
    chrome: &impl ChromeUi,
    view: &webview_rustkit::RustKitView,
    step: impl FnOnce(&webview_rustkit::RustKitView) -> bool,
) -> bool {
    let started = step(view);
    if started {
        show_document_url(state, chrome, view.page_tab());
    }
    started
}

/// What the browser's own Back, Forward and Reload do, the buttons and the shortcuts.
#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum HistoryStep {
    Back,
    Forward,
    Reload,
}

/// The person sent the tab somewhere or came back to it: what they type next is for its page. The address bar shows the
/// page's URL and lets go of the focus.
pub(crate) fn page_takes_keyboard(content: &impl ContentWebViewOps, chrome: &impl ChromeUi) {
    let _ = chrome.eval(crate::RELEASE_ADDRESS_BAR_JS);
    content.take_keyboard();
}

/// Another view than the chrome has the keyboard now: the address bar lets go of the focus. The chrome's page does not
/// notice by itself, and Back or Forward would find the focus still in the bar ([`keyboard_after_step`]). What was typed
/// stays there.
pub(crate) fn bar_lets_go(chrome: &(impl ChromeUi + ?Sized)) {
    let _ = chrome.eval("document.getElementById('urlInput').blur();");
}

/// A click on `view`, a page, a panel or the chrome itself, gives it the keyboard.
#[cfg(target_os = "macos")]
pub(crate) fn click_takes_keyboard(view: &impl ContentWebViewOps, on_chrome: bool, chrome: &(impl ChromeUi + ?Sized)) {
    view.take_keyboard();
    if !on_chrome {
        bar_lets_go(chrome);
    }
}

/// The keyboard after the person's own `step`, as in Chrome 148: an open find bar closes, and the page has it. The
/// address bar loses it to a Reload, but keeps it for Back and Forward, and for a Reload of the start page; only the
/// chrome's page knows whether it has it, and answers `focus_page` when not ([`on_focus_page`]).
#[cfg(target_os = "macos")]
pub(crate) fn keyboard_after_step(
    state: &Arc<Mutex<AppState>>,
    content: &impl ContentWebViewOps,
    chrome: &impl ChromeUi,
    step: HistoryStep,
) {
    let _ = chrome.eval("endFind();");
    let on_start_page = || state.lock().is_ok_and(|s| s.shell.get_active_tab().is_some_and(|t| crate::is_new_tab_url(t.url.as_str())));
    match step {
        HistoryStep::Reload if !on_start_page() => page_takes_keyboard(content, chrome),
        _ => {
            let _ = chrome.eval(&format!("keepAddressBarOrFocusPage({});", webview_rustkit::keyboard_moves()));
        }
    }
}

/// `UserEvent::FocusPage`: the address bar did not have the keyboard, so the page takes it, unless the person has moved
/// it since (`moves`, [`webview_rustkit::keyboard_moves`] when the chrome was asked).
#[cfg(target_os = "macos")]
pub(crate) fn on_focus_page(content: &impl ContentWebViewOps, moves: u64) {
    if moves == webview_rustkit::keyboard_moves() {
        content.take_keyboard();
    }
}

/// `UserEvent::GoBack`, `GoForward` and `Reload`: the step ([`on_history_step`]) and the keyboard after it.
#[cfg(target_os = "macos")]
pub(crate) fn on_step_event(
    state: &Arc<Mutex<AppState>>,
    chrome: &impl ChromeUi,
    view: &webview_rustkit::RustKitView,
    step: HistoryStep,
) {
    info!("{step:?}");
    let started = on_history_step(state, chrome, view, |v| match step {
        HistoryStep::Back => v.nav_back(),
        HistoryStep::Forward => v.nav_forward(),
        HistoryStep::Reload => v.nav_reload(),
    });
    if started {
        keyboard_after_step(state, view, chrome, step);
    } else {
        info!("{step:?}: nowhere to go");
    }
}

/// Whether `kind` is the user using the page: a press or a key, not the pointer passing or a
/// key let go.
#[cfg(target_os = "macos")]
pub(crate) fn uses_page(kind: &rustkit_viewhost::InputKind) -> bool {
    use rustkit_viewhost::{InputKind, PointerInput};
    match kind {
        InputKind::Pointer(p) => p.down && matches!(p.input, PointerInput::Button | PointerInput::Secondary),
        InputKind::Key(_) | InputKind::Ime(_) | InputKind::Edit(_) | InputKind::Accessibility(_) => true,
        InputKind::Wheel(_) | InputKind::KeyEquivalent { .. } => false,
    }
}

/// The events for what `view`'s page reported since the last turn. `own_tab` is the tab the
/// view shows: its URL and title go there, even if another tab is active by the time they
/// are handled.
#[cfg(target_os = "macos")]
pub(crate) fn page_update_events(view: &webview_rustkit::RustKitView, own_tab: Option<u64>) -> Vec<UserEvent> {
    use crate::webview::IWebContent as _;
    let updates = view.take_chrome_updates();
    let mut out = Vec::new();
    if let Some(tab) = own_tab.filter(|_| updates.url.is_some() || updates.title.is_some() || updates.settled) {
        out.push(UserEvent::TabPageUpdate { tab, url: updates.url.clone(), title: updates.title.clone(), settled: updates.settled });
    }
    if let Some(url) = updates.url {
        if own_tab.is_none() {
            out.push(UserEvent::UpdateUrl(url.clone()));
            out.push(UserEvent::UpdateActiveTabUrl(url));
        }
    }
    if updates.history {
        out.push(UserEvent::NavigationStateChanged { can_go_back: view.can_go_back(), can_go_forward: view.can_go_forward() });
    }
    if let Some(title) = updates.title.filter(|_| own_tab.is_none()) {
        out.push(UserEvent::UpdateTitle(title));
    }
    if updates.started {
        out.push(UserEvent::SetLoading(true));
    }
    if updates.loading == Some(false) {
        out.push(UserEvent::SetLoading(false));
        out.push(UserEvent::SyncShieldStats);
    }
    if let Some(url) = updates.finished {
        out.push(UserEvent::RecordVisit { url });
    }
    out
}
