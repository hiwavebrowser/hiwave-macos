//! The shield button opens a per-site panel: "Allow ads on <site>" or "Block on <site>" for the
//! shown page, and the global switch. Run on chrome.html in a headless RustKit view with the app's
//! IPC handler and shield sync, as the RustKit chrome does.

use super::App;
use crate::ipc::{self, IpcMessage};
use crate::ChromeUi;

impl App {
    /// The shield state as the app sends it (`sync_shield_to_chrome`), applied.
    fn sync_shield(&self) {
        crate::sync_shield_to_chrome(&self.state, &self.chrome);
        self.end_turn();
    }

    fn click(&self, id: &str) {
        self.chrome.eval(&format!("document.getElementById('{id}').click()")).expect("click");
    }

    /// The `set_shield_site_exception` / `toggle_shield` messages the chrome posted, parsed.
    fn take_shield_messages(&self) -> Vec<IpcMessage> {
        let joined = self.chrome.read(
            "window.__posted.splice(0).filter(function (m) { var c = JSON.parse(m).cmd; return c === 'set_shield_site_exception' || c === 'toggle_shield'; }).map(encodeURIComponent).join(' ')",
        );
        joined
            .split(' ')
            .filter(|s| !s.is_empty())
            .map(|s| serde_json::from_str(&urlencoding::decode(s).expect("utf-8")).expect("a message the app parses"))
            .collect()
    }
}

#[test]
fn the_shield_panel_allows_then_blocks_the_shown_site() {
    let app = App::with_tabs(1);
    app.sync_shield();
    assert_eq!(app.chrome.read("document.getElementById('shieldPanel').classList.contains('hidden')"), "true");
    assert_eq!(app.chrome.read("document.getElementById('shieldBtn').classList.contains('site-allowed')"), "false");

    app.click("shieldBtn");
    app.end_turn();
    assert_eq!(app.chrome.read("document.getElementById('shieldPanel').classList.contains('hidden')"), "false", "the panel opens");
    assert_eq!(app.chrome.read("document.getElementById('shieldSiteBtn').textContent"), "Allow ads on 127.0.0.1");
    assert!(app.take_shield_messages().is_empty(), "opening the panel changes nothing");

    app.click("shieldSiteBtn");
    let posted = app.take_shield_messages();
    assert!(
        matches!(posted.as_slice(), [IpcMessage::SetShieldSiteException { site, allowed: true }] if site == "127.0.0.1"),
        "{posted:?}"
    );
    let response = ipc::commands::handle_message(&app.state, posted.into_iter().next().unwrap());
    let events = crate::shield_exception_events(&app.state, &response);
    assert!(events.iter().any(|e| matches!(e, crate::UserEvent::Reload)), "the shown tab reloads");
    app.sync_shield();
    assert_eq!(app.chrome.read("document.getElementById('shieldBtn').classList.contains('site-allowed')"), "true", "a distinct state");
    assert_eq!(app.chrome.read("document.getElementById('shieldPanel').classList.contains('hidden')"), "true", "the choice closes it");

    app.click("shieldBtn");
    app.end_turn();
    assert_eq!(app.chrome.read("document.getElementById('shieldSiteBtn').textContent"), "Block on 127.0.0.1");
    app.click("shieldSiteBtn");
    let posted = app.take_shield_messages();
    assert!(matches!(posted.as_slice(), [IpcMessage::SetShieldSiteException { allowed: false, .. }]), "{posted:?}");
    let _ = ipc::commands::handle_message(&app.state, posted.into_iter().next().unwrap());
    app.sync_shield();
    assert_eq!(app.chrome.read("document.getElementById('shieldBtn').classList.contains('site-allowed')"), "false");
}

/// The global switch stays in the panel.
#[test]
fn the_shield_panel_keeps_the_global_switch() {
    let app = App::with_tabs(1);
    app.sync_shield();
    app.click("shieldBtn");
    app.end_turn();
    assert_eq!(app.chrome.read("document.getElementById('shieldGlobalBtn').textContent"), "Turn Shield off everywhere");
    app.click("shieldGlobalBtn");
    let posted = app.take_shield_messages();
    assert!(matches!(posted.as_slice(), [IpcMessage::ToggleShield { enabled: false }]), "{posted:?}");
}
