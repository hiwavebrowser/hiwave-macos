//! The browser's own `hiwave://` pages open from the browser's UI only.
//!
//! Chrome opens a `chrome://` page for its address bar, menus and its own
//! pages, and not for a web page: a link, a form, `location`, a meta
//! refresh or `window.open` to one leaves the page where it is, with
//! "Not allowed to load local resource: <url>" in the console. These run
//! the app's navigation handler (`navigate_content`) on recording views;
//! the page paths themselves, on a real content view, are in
//! `webview_rustkit`'s tests.

use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use crate::content_webview_trait::ContentWebViewOps;
use crate::ipc::{self, IpcMessage};
use crate::{navigate_content, AppState, ChromeUi, NavInitiator, NavOutcome};

/// A content view that records what it was asked to load.
#[derive(Default)]
pub(crate) struct RecordingContent {
    pub(crate) loads: RefCell<Vec<String>>,
    /// The URLs the person asked for (`load_asked_by`), and how many loads came before each.
    pub(crate) by_user: RefCell<Vec<(String, usize)>>,
    /// Who each `load_url` was asked by.
    asked_by: RefCell<Vec<NavInitiator>>,
    /// How many times the app gave the page the keyboard (`take_keyboard`).
    pub(crate) keyboard_taken: std::cell::Cell<usize>,
}

impl ContentWebViewOps for RecordingContent {
    fn load_url(&self, url: &str, by: NavInitiator) -> Result<(), String> {
        self.asked_by.borrow_mut().push(by);
        self.loads.borrow_mut().push(format!("url {url}"));
        Ok(())
    }
    fn load_html(&self, html: &str) -> Result<(), String> {
        let page = if html == crate::about_html() { "about" } else { "report" };
        self.loads.borrow_mut().push(format!("html {page}"));
        Ok(())
    }
    fn evaluate_script(&self, _script: &str) -> Result<(), String> {
        Ok(())
    }
    fn set_bounds(&self, _rect: crate::Rect) -> Result<(), String> {
        Ok(())
    }
    fn unload_to_blank(&self) {
        self.loads.borrow_mut().push("unload".to_string());
    }
    fn load_asked_by(&self, url: &str, by: rustkit_engine::AskedBy) {
        assert_eq!(by, rustkit_engine::AskedBy::User);
        self.by_user.borrow_mut().push((url.to_string(), self.loads.borrow().len()));
    }
    fn take_keyboard(&self) {
        self.keyboard_taken.set(self.keyboard_taken.get() + 1);
    }
}

/// A chrome view that records the scripts sent to it.
#[derive(Default)]
pub(crate) struct RecordingChrome {
    pub(crate) scripts: RefCell<Vec<String>>,
}

impl ChromeUi for RecordingChrome {
    fn eval(&self, js: &str) -> Result<(), String> {
        self.scripts.borrow_mut().push(js.to_string());
        Ok(())
    }
    fn place(&self, _rect: crate::Rect) {}
}

impl RecordingChrome {
    /// Whether the chrome was told a new address-bar URL.
    pub(crate) fn told_url(&self) -> bool {
        self.scripts.borrow().iter().any(|s| s.contains("\"url\""))
    }
}

/// App state with one tab open on `url`, active.
pub(crate) fn state_with_tab(url: &str) -> (Arc<Mutex<AppState>>, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("temp dir");
    let config = crate::state::AppConfig {
        data_dir: dir.path().to_path_buf(),
        download_dir: dir.path().join("downloads"),
        ..Default::default()
    };
    let state = Arc::new(Mutex::new(AppState::new(config).expect("app state")));
    let _ = ipc::commands::handle_message(&state, IpcMessage::CreateTab { url: Some(url.to_string()) });
    (state, dir)
}

pub(crate) fn active_tab_url(state: &Arc<Mutex<AppState>>) -> String {
    let s = state.lock().unwrap();
    s.shell.get_active_tab().map(|tab| tab.url.to_string()).unwrap_or_default()
}

const PAGE: &str = "http://127.0.0.1/page";

/// What a page-started navigation to `url` did: the outcome, the loads,
/// whether the bar was told, and the tab's URL after.
fn from_page(url: &str) -> (NavOutcome, Vec<String>, bool, String) {
    let (state, _dir) = state_with_tab(PAGE);
    let content = RecordingContent::default();
    let chrome = RecordingChrome::default();
    let outcome = navigate_content(url.to_string(), NavInitiator::Page, &state, &content, &chrome);
    let loads = content.loads.borrow().clone();
    (outcome, loads, chrome.told_url(), active_tab_url(&state))
}

#[test]
fn a_page_cannot_open_the_browsers_own_pages() {
    for url in [
        "hiwave://report",
        "hiwave://about",
        "hiwave://newtab",
        "hiwave://settings",
        "HIWAVE://report",
        "HiWave://about",
        "hiwave:report",
        " hiwave://report",
        "hiwave://report/",
        "hiwave://report?x=1",
    ] {
        let (outcome, loads, told, tab) = from_page(url);
        assert_eq!(outcome, NavOutcome::Refused, "{url:?} was followed");
        assert!(loads.is_empty(), "{url:?} loaded {loads:?}");
        assert!(!told, "{url:?} changed the address bar");
        assert_eq!(tab, PAGE, "{url:?} changed the tab's URL");
    }
}

#[test]
fn a_page_still_goes_to_web_urls() {
    let (outcome, loads, told, tab) = from_page("http://127.0.0.1/next");
    assert_eq!(outcome, NavOutcome::Followed);
    assert_eq!(loads, vec!["url http://127.0.0.1/next".to_string()]);
    assert!(told);
    assert_eq!(tab, PAGE, "the tab is at its document's URL until the next one is there");
}

/// The address bar, a menu, the command palette, the tab strip and session
/// restore send `NavInitiator::Browser`.
#[test]
fn the_browser_ui_opens_its_own_pages() {
    for (url, load) in [
        ("hiwave://report", "html report"),
        ("hiwave://about", "html about"),
        ("hiwave://newtab", "html about"),
    ] {
        let (state, _dir) = state_with_tab(PAGE);
        let content = RecordingContent::default();
        let chrome = RecordingChrome::default();
        let outcome = navigate_content(url.to_string(), NavInitiator::Browser, &state, &content, &chrome);
        assert_eq!(outcome, NavOutcome::Followed, "{url}");
        assert_eq!(*content.loads.borrow(), vec![load.to_string()], "{url}");
        assert!(chrome.told_url(), "{url}: the bar was not told");
        if url != "hiwave://newtab" {
            assert_eq!(active_tab_url(&state), url);
        }
    }
}

/// Only `hiwave:` URLs are the browser's: a page-started navigation to
/// anything else is unchanged by the initiator.
#[test]
fn the_initiator_changes_nothing_for_other_urls() {
    for url in ["http://127.0.0.1/a", "https://example.test/b", "about:blank", "about:srcdoc"] {
        let run = |initiator| {
            let (state, _dir) = state_with_tab(PAGE);
            let content = RecordingContent::default();
            let chrome = RecordingChrome::default();
            let outcome = navigate_content(url.to_string(), initiator, &state, &content, &chrome);
            let loads = content.loads.borrow().clone();
            (outcome, loads, active_tab_url(&state))
        };
        assert_eq!(run(NavInitiator::Page), run(NavInitiator::Browser), "{url}");
    }
}

/// WINDOW-OPEN: a tab a page asks for becomes the active tab with that URL, the opener's
/// tab kept; the browser's own pages and `javascript:`/`data:` URLs make no tab. Run by
/// `cargo test -p hiwave-app --features rustkit --bin hiwave open_page_tab`.
#[test]
fn open_page_tab_makes_an_active_tab_for_web_urls_only() {
    let (state, _dir) = state_with_tab(PAGE);
    let count = |s: &Arc<Mutex<AppState>>| s.lock().unwrap().shell.list_tabs(None).len();
    let before = count(&state);
    let made = crate::open_page_tab(&state, "http://127.0.0.1/popup.html").expect("a tab");
    assert_eq!(count(&state), before + 1, "a tab was added, the opener's kept");
    assert_eq!(active_tab_url(&state), "http://127.0.0.1/popup.html");
    assert_eq!(state.lock().unwrap().shell.get_active_tab().map(|t| t.id), Some(made), "the tab it names");
    assert!(crate::open_page_tab(&state, "about:blank").is_some());
    for refused in ["hiwave://settings", "javascript:alert(1)", "data:text/html,x", "file:///etc/hosts"] {
        assert!(crate::open_page_tab(&state, refused).is_none(), "{refused} became a tab");
    }
    assert_eq!(count(&state), before + 2);
}

/// OPEN-URL: a link from another app becomes a new, active tab with that URL, the current tab
/// kept; anything `external_urls::accepted` refuses makes no tab. Run by
/// `cargo test -p hiwave-app --features rustkit --bin hiwave external_url`.
#[test]
fn open_external_url_makes_an_active_tab_for_web_urls_only() {
    let (state, _dir) = state_with_tab(PAGE);
    let count = |s: &Arc<Mutex<AppState>>| s.lock().unwrap().shell.list_tabs(None).len();
    let before = count(&state);
    let made = crate::open_external_url(&state, "https://example.com/from-mail").expect("a tab");
    assert_eq!(count(&state), before + 1, "a tab was added, the current one kept");
    assert_eq!(active_tab_url(&state), "https://example.com/from-mail");
    assert_eq!(state.lock().unwrap().shell.get_active_tab().map(|t| t.id), Some(made));
    // WINDOW-CLOSE: the person's tab, not a page's: its page may close it with one entry only.
    assert!(!state.lock().unwrap().opened_by_page.contains(&made), "another app's link is no page's tab");
    for refused in ["about:blank", "hiwave://settings", "javascript:alert(1)", "file:///etc/hosts", "data:text/html,x"] {
        assert!(crate::open_external_url(&state, refused).is_none(), "{refused} became a tab");
    }
    assert_eq!(count(&state), before + 1);
}

/// The engine hears that the person asked for an address typed or picked in the browser, before it
/// loads, by the address it loads; and nothing of the kind for a page's own navigation.
#[test]
fn only_the_browsers_own_navigation_is_the_persons() {
    for (typed, loaded) in [("https://site.test/a.zip", "https://site.test/a.zip"), ("site.test/a.zip", "https://site.test/a.zip")] {
        for (initiator, asked) in [(NavInitiator::Browser, vec![(loaded.to_string(), 0)]), (NavInitiator::Page, vec![])] {
            let (state, _dir) = state_with_tab(PAGE);
            let content = RecordingContent::default();
            navigate_content(typed.to_string(), initiator, &state, &content, &RecordingChrome::default());
            assert_eq!(*content.loads.borrow(), [format!("url {loaded}")]);
            assert_eq!(*content.by_user.borrow(), asked, "{typed}");
        }
    }
}

/// Which cookies a load sends follows who started it (SameSite): the user, a page, or whoever started the page a
/// tab shows again.
#[test]
fn a_load_says_who_started_it() {
    use rustkit_engine::LoadBy;
    for (initiator, by) in [
        (NavInitiator::Browser, LoadBy::User),
        (NavInitiator::OtherApp, LoadBy::User),
        (NavInitiator::Page, LoadBy::Page),
        (NavInitiator::Shown, LoadBy::Again),
    ] {
        let (state, _dir) = state_with_tab(PAGE);
        let content = RecordingContent::default();
        navigate_content("http://127.0.0.1/next".into(), initiator, &state, &content, &RecordingChrome::default());
        assert_eq!(*content.asked_by.borrow(), [initiator]);
        assert_eq!(initiator.load_by(), by, "{initiator:?}");
    }
}

/// A link from another app is the user's, but opens no browser page.
#[test]
fn another_app_cannot_open_the_browsers_own_pages() {
    let (state, _dir) = state_with_tab(PAGE);
    let content = RecordingContent::default();
    let outcome = navigate_content("hiwave://settings".into(), NavInitiator::OtherApp, &state, &content, &RecordingChrome::default());
    assert_eq!(outcome, NavOutcome::Refused);
    assert!(content.loads.borrow().is_empty());
}

/// OPEN-URL R2: a `NavigateTab` for a new tab goes to it only while it is the one shown; after a tab
/// switch got there first it goes nowhere, and the new tab keeps its URL to load when selected.
#[test]
fn navigate_tab_goes_only_to_the_tab_still_shown() {
    let (state, _dir) = state_with_tab(PAGE);
    let first = state.lock().unwrap().shell.get_active_tab().map(|t| t.id).expect("a tab");
    let made = crate::open_external_url(&state, "https://example.com/from-mail").expect("a tab");
    assert!(crate::tab_is_shown(&state, made.0));
    state.lock().unwrap().shell.set_active_tab(first).expect("switch back");
    assert!(!crate::tab_is_shown(&state, made.0), "the switch came first");
    let kept = state.lock().unwrap().shell.list_tabs(None).into_iter().find(|t| t.id == made).map(|t| t.url.to_string());
    assert_eq!(kept.as_deref(), Some("https://example.com/from-mail"));
}
