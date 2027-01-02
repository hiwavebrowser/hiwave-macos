//! Every way into a workspace with no tab leaves no page on screen, and the page that was there comes back with
//! its tab; an import that closes the shown tab shows one of its own, or none. The chrome's own messages go
//! through `handle_chrome_ipc`, and its events as the event loop handles them, with the one shared view and with
//! a view per tab. On the content thread, the app's default.

use std::cell::RefCell;

use serde_json::json;

use super::*;
use crate::internal_nav_tests::{active_tab_url, state_with_tab, RecordingChrome};
use crate::tab_close_lifecycle::{clear_content_view, import_state_data, EventSender};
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

    /// The settings page's import of the shown workspace with tabs at `paths`, and the events it sends.
    fn import(&self, paths: &[&str], replace: bool) {
        let name = self.state.lock().unwrap().shell.get_active_workspace().map(|w| w.name.clone());
        let tabs: Vec<_> = paths.iter().map(|p| json!({ "url": format!("{}{p}", self.base), "locked": false })).collect();
        let export = json!({ "version": "1.0", "exported_at": 0, "workspaces": [{ "name": name, "tabs": tabs }], "shelf": {} });
        let sent = Sent::default();
        let answer = import_state_data(&self.state, &sent, export.to_string(), replace);
        let expected = json!({
            "type": "import_data_result", "success": true, "workspaces_created": 0, "tabs_created": paths.len(), "errors": []
        });
        assert_eq!(answer, expected, "{}", self.what);
        sent.0.into_inner().into_iter().for_each(|event| self.handle(event));
    }

    /// The tab at `path` that an import brought is the shown one.
    fn shows_imported(&self, path: &str) {
        self.arrives(path, &self.what);
        assert!(self.told("url").contains(&format!("{}{path}", self.base)), "{}: the address bar: {}", self.what, self.told("url"));
        assert!(!rk(&self.turn()).nav_back(), "{}: the closed tab's history", self.what);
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

/// Then an import that replaces nothing brings the empty workspace a tab.
fn imports_no_tabs(app: App) {
    app.import(&[], true);
    app.is_blank("an import with no tabs");
    app.import(&["/three"], false);
    app.shows_imported("/three");
}

fn imports_tabs(app: App) {
    app.import(&["/three", "/four"], true);
    app.shows_imported("/three");
}

#[test]
fn an_import_with_no_tabs_leaves_no_page_in_the_shared_view() {
    imports_no_tabs(App::on_two(false));
}

#[test]
fn an_import_with_no_tabs_leaves_no_page_with_a_view_per_tab() {
    imports_no_tabs(App::on_two(true));
}

#[test]
fn an_import_shows_its_first_tab_in_the_shared_view() {
    imports_tabs(App::on_two(false));
}

#[test]
fn an_import_shows_its_first_tab_with_a_view_per_tab() {
    imports_tabs(App::on_two(true));
}

/// A second import of the same tabs shows a new tab too: no two tabs of a run have the same id, and an export
/// carries none, so the ids before and after tell.
#[test]
fn importing_the_shown_page_again_shows_the_new_tab() {
    each_mode(|app| {
        let before = app.tab();
        app.import(&["/two"], true);
        assert_ne!(app.tab(), before, "{}", app.what);
        app.shows_imported("/two");
        assert_eq!(read(&app.turn(), "window.kept"), "undefined", "{}: the closed tab's page", app.what);
    });
}
