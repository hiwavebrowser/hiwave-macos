//! #1842 batch 208: the app panicked at startup ("RefCell already borrowed", main.rs:4885) with
//! VIEW-PER-TAB merged, flag on or off. The event loop's `UserEvent::Navigate` arm held the
//! `tab_views` borrow of an `if let` scrutinee through its block and took `borrow_mut` inside it.
//! The first `Navigate` is the restored session's tab (`initial_url`, queued before the loop
//! starts), so every launch with a restored tab died before its first page.
//!
//! These run startup as `main` does it: an app state whose active tab is the restored one,
//! `TabViews::new` over the startup content view with that tab active, then the restore's
//! `UserEvent::Navigate` through the event loop's own handler ([`crate::on_navigate`]), then a
//! `UserEvent::NewTab` ([`crate::on_new_tab`]). Flag off and on (`view_per_tab_enabled`'s value).

use std::sync::{Arc, Mutex};

use rustkit_viewhost::Bounds;

use crate::ipc::{self, IpcMessage};
use crate::tab_views::TabViews;
use crate::webview_rustkit::RustKitView;
use crate::{on_navigate, on_new_tab, AppState, ChromeUi, NavInitiator, NavOutcome, UnifiedContentWebView};

/// The restored tab's page: no server listens there, so the load fails fast; what matters is
/// that the event loop gets through the navigation.
const RESTORED: &str = "http://127.0.0.1:9/restored";

#[derive(Default)]
struct Chrome(std::cell::RefCell<Vec<String>>);

impl ChromeUi for Chrome {
    fn eval(&self, js: &str) -> Result<(), String> {
        self.0.borrow_mut().push(js.to_string());
        Ok(())
    }
    fn place(&self, _rect: crate::Rect) {}
}

/// An app state as a launch with a saved session leaves it: the restored tab active.
fn restored_state() -> (Arc<Mutex<AppState>>, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("temp dir");
    let config = crate::state::AppConfig {
        data_dir: dir.path().to_path_buf(),
        download_dir: dir.path().join("downloads"),
        ..Default::default()
    };
    let state = Arc::new(Mutex::new(AppState::new(config).expect("app state")));
    let _ = ipc::commands::handle_message(&state, IpcMessage::CreateTab { url: Some(RESTORED.to_string()) });
    (state, dir)
}

#[test]
fn startup_with_a_restored_tab_gets_through_its_first_navigation() {
    for per_tab in [false, true] {
        let (state, _dir) = restored_state();
        // As `main`: the restored tab's URL, the active tab, the startup content view.
        let (initial_url, active) = {
            let s = state.lock().unwrap();
            let tab = s.shell.get_active_tab().expect("the restored tab");
            (tab.url.to_string(), tab.id)
        };
        assert_eq!(initial_url, RESTORED, "per_tab={per_tab}");
        let content =
            Arc::new(UnifiedContentWebView::RustKit(Arc::new(RustKitView::headless_content(Bounds::new(0, 0, 800, 600)))));
        let views = std::cell::RefCell::new(TabViews::new(per_tab, Some(active), Arc::clone(&content)));
        let chrome = Chrome::default();

        // The restore: the first `UserEvent::Navigate` the loop handles.
        let outcome = on_navigate(&views, initial_url.clone(), NavInitiator::Browser, &state, &*content, &chrome);
        assert!(outcome == NavOutcome::Followed, "per_tab={per_tab}: the restore navigation is followed");
        assert_eq!(views.borrow().active_tab(), Some(active), "per_tab={per_tab}");
        if per_tab {
            assert!(!views.borrow_mut().take_fresh(active), "the restored tab's view has its document");
        }
        // And the loop goes on: a new tab page in the shown view.
        on_new_tab(&views, &state, &*content, &chrome);
        assert!(views.try_borrow_mut().is_ok(), "per_tab={per_tab}: no borrow outlives the events");
    }
}

/// #2116 smoke: every launch hung before the content view was made. Startup built the shared
/// shield with `state.lock()` twice in one expression; the first guard lives to the end of the
/// statement, so the second lock waited on it for ever (no window, no restored page).
#[test]
fn the_content_shield_is_read_from_the_state_without_deadlock() {
    let (state, _dir) = restored_state();
    // AppState is not Send, so the call stays here and a watchdog ends a hung run.
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = Arc::clone(&done);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(5));
        if !seen.load(std::sync::atomic::Ordering::SeqCst) {
            eprintln!("reading the content shield from the app state did not return (deadlock)");
            std::process::abort();
        }
    });
    let _shield = crate::content_shield_of(&state);
    done.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(state.try_lock().is_ok(), "the app state is left locked");
}
