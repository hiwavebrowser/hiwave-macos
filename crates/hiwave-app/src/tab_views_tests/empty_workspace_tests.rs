//! Every way into a workspace with no tab leaves no page on screen, and the page that was there comes back with
//! its tab: the chrome's own messages through `handle_chrome_ipc`, and its events as the event loop handles them,
//! with the one shared view and with a view per tab. On the content thread, the app's default.

use std::cell::RefCell;

use serde_json::json;

use super::*;
use crate::internal_nav_tests::{active_tab_url, state_with_tab, RecordingChrome};
use crate::tab_close_lifecycle::{clear_content_view, EventSender};
use crate::webview_rustkit::ChromeUpdates;
use crate::{AppState, NavInitiator, UserEvent};

#[derive(Default)]
struct Sent(RefCell<Vec<UserEvent>>);

impl EventSender for Sent {
    fn send_event(&self, event: UserEvent) -> bool {
        self.0.borrow_mut().push(event);
        true
    }
}

struct App {
    base: String,
    what: String,
    state: Arc<std::sync::Mutex<AppState>>,
    views: RefCell<TabViews>,
    chrome: RecordingChrome,
    _dir: tempfile::TempDir,
}

impl App {
    /// One workspace with one tab, which has gone from /one to /two.
    fn on_two(per_tab: bool) -> App {
        let base = titled_server();
        let (state, dir) = state_with_tab(&format!("{base}/one"));
        let tab = state.lock().unwrap().shell.get_active_tab().map(|t| t.id);
        let app = App {
            base,
            what: format!("per_tab={per_tab}"),
            state,
            views: RefCell::new(TabViews::new(per_tab, tab, make(Mode::ContentThread))),
            chrome: RecordingChrome::default(),
            _dir: dir,
        };
        for path in ["/one", "/two"] {
            app.handle(UserEvent::Navigate(format!("{}{path}", app.base), NavInitiator::Browser));
            app.arrives(path, &app.what);
        }
        read(&app.turn(), "window.kept = 'kept'");
        app
    }

    fn turn(&self) -> Arc<UnifiedContentWebView> {
        crate::reconcile_tab_views(&self.views, &self.state, || Some(make(Mode::ContentThread)), &self.chrome)
    }

    /// What the shown page reported, told to the chrome.
    fn report(&self, shown: &UnifiedContentWebView) {
        let _ = rk(shown).process_events();
        for event in crate::page_update_events(rk(shown), rk(shown).page_tab()) {
            match event {
                UserEvent::TabPageUpdate { tab, url, title, settled } => {
                    let updates = ChromeUpdates { url, title, settled, ..Default::default() };
                    crate::on_tab_page_update(&self.state, &self.chrome, tab, &updates);
                }
                UserEvent::UpdateUrl(url) => crate::chrome_url(&self.chrome, &url),
                _ => {}
            }
        }
    }

    /// Until the shown page is `path`'s and the tab is there.
    fn arrives(&self, path: &str, what: &str) {
        let shown = self.turn();
        titled(&shown, path, what, &|shown| self.report(shown));
        let url = format!("{}{path}", self.base);
        let deadline = Instant::now() + EVENT_LIMIT;
        while active_tab_url(&self.state) != url {
            assert!(Instant::now() < deadline, "{what}: the tab is at {}", active_tab_url(&self.state));
            self.report(&shown);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn handle(&self, event: UserEvent) {
        let shown = self.turn();
        match event {
            UserEvent::Navigate(url, by) => {
                crate::on_navigate(&self.views, url, by, &self.state, &*shown, &self.chrome);
            }
            UserEvent::ShowSelectedTab(tab) => {
                crate::on_show_selected_tab(&self.views, &self.state, &shown, &self.chrome, tab);
            }
            UserEvent::ClearContent => {
                let shared = !self.views.borrow().per_tab();
                clear_content_view(&self.state, shared.then_some(&*shown), &self.chrome);
            }
            _ => {}
        }
        self.report(&shown);
    }

    /// A message from the chrome, and the events it sends.
    fn send(&self, message: serde_json::Value) {
        let sent = Sent::default();
        crate::handle_chrome_ipc(&message.to_string(), &sent, &self.state);
        sent.0.into_inner().into_iter().for_each(|event| self.handle(event));
    }

    fn tab(&self) -> String {
        self.state.lock().unwrap().shell.get_active_tab().map(|t| t.id.0.to_string()).expect("a tab")
    }

    fn workspace(&self) -> String {
        self.state.lock().unwrap().shell.get_active_workspace().map(|w| w.id.0.to_string()).expect("a workspace")
    }

    /// A new workspace made from the sidebar; it is not the active one yet.
    fn new_workspace(&self) -> String {
        self.send(json!({ "cmd": "create_workspace", "name": "other" }));
        self.state.lock().unwrap().shell.list_workspaces().last().map(|w| w.id.0.to_string()).expect("a workspace")
    }

    fn activate(&self, workspace: &str) {
        self.send(json!({ "cmd": "activate_workspace", "id": workspace }));
    }

    /// The last `key` state the chrome was told.
    fn told(&self, key: &str) -> String {
        let scripts = self.chrome.scripts.borrow();
        let state = scripts.iter().rev().find(|s| s.contains(&format!("({{\"{key}\":")));
        state.cloned().unwrap_or_default()
    }

    /// No page is on screen, to see, click or type into, and the chrome names none.
    fn is_blank(&self, when: &str) {
        let what = format!("{}, {when}", self.what);
        assert!(self.state.lock().unwrap().shell.get_active_tab().is_none(), "{what}: no tab is shown");
        let shown = self.turn();
        self.report(&shown);
        let text = "document.documentElement ? document.documentElement.textContent : ''";
        assert_eq!(read_until(&shown, text, |t| t.is_empty()), "", "{what}: a page is still there");
        assert!(!self.told("url").contains(&self.base), "{what}: the address bar: {}", self.told("url"));
        assert!(self.told("title").contains("{\"title\":\"\"}"), "{what}: the title: {}", self.told("title"));
    }

    /// The tab's page is on screen again as a tab switch shows it: with a view of its own as it was left, with the
    /// shared view loaded again; Back leads to /one. Then the tab is on /two once more.
    fn is_back(&self, when: &str) {
        let what = format!("{}, {when}", self.what);
        self.arrives("/two", &what);
        assert!(self.told("url").contains(&format!("{}/two", self.base)), "{what}: the address bar: {}", self.told("url"));
        let kept = if self.views.borrow().per_tab() { "kept" } else { "undefined" };
        assert_eq!(read(&self.turn(), "window.kept"), kept, "{what}: the page as it was left");
        let shown = self.turn();
        assert!(rk(&shown).page_visible(), "{what}: the page is visible");
        assert!(rk(&shown).nav_back(), "{what}: nowhere to go back to");
        self.arrives("/one", &what);
        assert!(rk(&shown).nav_forward(), "{what}: nowhere to go forward to");
        self.arrives("/two", &what);
        read(&shown, "window.kept = 'kept'");
    }
}

fn each_mode(check: impl Fn(App)) {
    for per_tab in [false, true] {
        check(App::on_two(per_tab));
    }
}

fn leaves_for_an_empty_workspace_and_returns(app: App) {
    let home = app.workspace();
    let other = app.new_workspace();
    assert_eq!(app.workspace(), home, "{}: a new workspace is not shown yet", app.what);
    for when in ["a new workspace", "the empty workspace again"] {
        app.activate(&other);
        app.is_blank(when);
        app.activate(&home);
        app.is_back(when);
    }
}

#[test]
fn an_empty_workspace_shows_no_page_and_the_first_ones_comes_back_in_the_shared_view() {
    leaves_for_an_empty_workspace_and_returns(App::on_two(false));
}

#[test]
fn an_empty_workspace_shows_no_page_and_the_first_ones_comes_back_with_a_view_per_tab() {
    leaves_for_an_empty_workspace_and_returns(App::on_two(true));
}

#[test]
fn moving_the_last_tab_away_leaves_no_page_and_the_page_goes_with_the_tab() {
    each_mode(|app| {
        let other = app.new_workspace();
        app.send(json!({ "cmd": "move_tab_to_workspace", "tab_id": app.tab(), "workspace_id": other }));
        app.is_blank("the last tab moved");
        app.activate(&other);
        app.is_back("the workspace it went to");
    });
}

#[test]
fn deleting_a_workspace_with_an_empty_one_next_leaves_no_page() {
    each_mode(|app| {
        let other = app.new_workspace();
        app.send(json!({ "cmd": "move_tab_to_workspace", "tab_id": app.tab(), "workspace_id": other }));
        app.activate(&other);
        app.arrives("/two", &app.what);
        app.send(json!({ "cmd": "delete_workspace", "id": other }));
        app.is_blank("its workspace deleted");
    });
}

#[test]
fn shelving_the_last_tab_leaves_no_page() {
    each_mode(|app| {
        app.send(json!({ "cmd": "add_to_shelf", "tab_id": app.tab() }));
        app.is_blank("the last tab shelved");
    });
}
