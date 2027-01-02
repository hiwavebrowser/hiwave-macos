//! A tab whose own address is a file: the file is asked for once and saved once, however the tab was
//! opened, and neither selecting a tab, starting the app, Reload nor Back asks for it again.
//!
//! The app's own handlers on a real content view, on its own thread and inline, over a server that
//! counts what it is asked for.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use hiwave_core::types::TabId;
use rustkit_engine::download::DownloadEvent;
use rustkit_viewhost::Bounds;

use super::App;
use crate::ipc::{self, IpcMessage};
use crate::tab_views::TabViews;
use crate::webview_rustkit::RustKitView;
use crate::{ChromeUi, NavInitiator, UnifiedContentWebView, UserEvent};

/// Serves a page at `/page*`, half a file at `/half` and a file anywhere else; `/turns` is a page once
/// and then a file. Nothing may be stored, so every load is a request. What it was asked for, in order.
fn server() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = Arc::clone(&asked);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = Vec::new();
            let mut buf = [0u8; 2048];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(n) if n > 0 => request.extend_from_slice(&buf[..n]),
                    _ => break,
                }
            }
            let Some(path) = String::from_utf8_lossy(&request).split_whitespace().nth(1).map(str::to_string) else { continue };
            let first = !log.lock().unwrap().contains(&path);
            log.lock().unwrap().push(path.clone());
            let (kind, length, body) = match path.as_str() {
                "/half" => ("application/zip", 1000, "only this"),
                "/turns" if first => ("text/html", 26, "<title>turns</title><p>one"),
                p if p.starts_with("/page") => ("text/html", 25, "<title>page</title><p>one"),
                _ => ("application/zip", 2, "PK"),
            };
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}");
        }
    });
    (base, asked)
}

struct Window {
    app: App,
    view: Arc<RustKitView>,
    content: Arc<UnifiedContentWebView>,
    views: RefCell<TabViews>,
    ends: (mpsc::Sender<DownloadEvent>, mpsc::Receiver<DownloadEvent>),
    base: String,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Window {
    /// The app with one tab at `path`, not loaded yet, as a saved session leaves it.
    fn at(path: &str, own_thread: bool) -> Self {
        let (base, asked) = server();
        let app = App::with_tabs(0);
        app.handle(IpcMessage::CreateTab { url: Some(format!("{base}{path}")) });
        let bounds = Bounds::new(0, 0, 800, 600);
        let view = Arc::new(if own_thread { RustKitView::headless_content(bounds) } else { RustKitView::headless(bounds) });
        let content = Arc::new(UnifiedContentWebView::RustKit(Arc::clone(&view)));
        let views = RefCell::new(TabViews::new(false, app.active().map(TabId), Arc::clone(&content)));
        let window = Self { app, view, content, views, ends: mpsc::channel(), base, asked };
        let url = window.address();
        window.go(url, NavInitiator::Browser);
        window
    }

    fn go(&self, url: String, by: NavInitiator) {
        crate::on_navigate(&self.views, url, by, &self.app.state, &*self.content, &self.app.chrome);
        self.settle();
    }

    /// A tab opened at `path` by another app, or by the page.
    fn open(&self, path: &str) -> TabId {
        crate::open_external_url(&self.app.state, &format!("{}{path}", self.base)).expect("a tab")
    }

    fn load(&self, tab: TabId, path: &str) {
        let url = format!("{}{path}", self.base);
        crate::on_navigate_tab(&self.views, tab.0, url, NavInitiator::Page, &self.app.state, &*self.content, &self.app.chrome);
        self.settle();
    }

    /// The event loop, until nothing has happened for a while.
    fn settle(&self) {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut quiet = Instant::now();
        while quiet.elapsed() < Duration::from_millis(500) {
            assert!(Instant::now() < deadline, "asked for {:?}", self.asked.lock().unwrap());
            if self.view.step_load() || self.view.page_loading() {
                quiet = Instant::now();
            }
            let _ = self.view.process_events();
            for file in self.view.take_downloads() {
                quiet = Instant::now();
                let event = crate::downloads::leave_emptied_tab(&file, self.view.page_tab(), &self.app.state);
                let ends = Mutex::new(self.ends.0.clone());
                file.start(self.app._dir.path().join("downloads"), Arc::new(move |e| drop(ends.lock().unwrap().send(e))));
                match event {
                    Some(UserEvent::EvaluateScript(script)) => self.app.chrome.eval(&script).expect("chrome script"),
                    Some(UserEvent::Navigate(url, by)) => {
                        crate::on_navigate(&self.views, url, by, &self.app.state, &*self.content, &self.app.chrome);
                    }
                    Some(other) => panic!("{other:?}"),
                    None => {}
                }
            }
            for event in crate::address_bar::page_update_events(&self.view, self.view.page_tab()) {
                if let UserEvent::TabPageUpdate { tab, url, title, settled } = event {
                    let updates = crate::webview_rustkit::ChromeUpdates { url, title, settled, ..Default::default() };
                    crate::address_bar::on_tab_page_update(&self.app.state, &self.app.chrome, tab, &updates);
                }
            }
            for msg in self.app.chrome.take_posted() {
                quiet = Instant::now();
                self.answer(msg);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The chrome's message, and the load of the tab it selects.
    fn answer(&self, msg: IpcMessage) {
        let ipc::IpcResponse::Success { data } = ipc::commands::handle_message(&self.app.state, msg) else { return };
        if let Some(id) = data["next_tab"].as_u64() {
            crate::on_show_selected_tab(&self.views, &self.app.state, &self.content, &self.app.chrome, id);
        }
    }

    fn select(&self, tab: u64) {
        self.answer(IpcMessage::ActivateTab { id: tab.to_string() });
        self.settle();
    }

    fn address(&self) -> String {
        self.app.state.lock().unwrap().shell.get_active_tab().expect("a tab").url.to_string()
    }

    /// The open tabs' addresses, less the server's.
    fn tabs(&self) -> Vec<String> {
        let state = self.app.state.lock().unwrap();
        state.shell.list_tabs(None).iter().map(|tab| tab.url.as_str().replace(&self.base, "")).collect()
    }

    fn times(&self, path: &str) -> usize {
        self.asked.lock().unwrap().iter().filter(|asked| *asked == path).count()
    }

    /// What was saved, once `downloads` are over: the folder's files, and how many failed.
    fn saved(&self, downloads: usize) -> (Vec<String>, usize) {
        let (mut ended, mut failed) = (0, 0);
        while ended < downloads {
            match self.ends.1.recv_timeout(Duration::from_secs(20)).expect("the download ends") {
                DownloadEvent::Failed { .. } => (ended, failed) = (ended + 1, failed + 1),
                DownloadEvent::Completed { .. } => ended += 1,
                _ => {}
            }
        }
        let mut names: Vec<_> = std::fs::read_dir(self.app._dir.path().join("downloads"))
            .unwrap()
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        (names, failed)
    }
}

#[test]
fn a_file_from_another_app_is_saved_once_and_its_tab_closes() {
    for own_thread in [true, false] {
        let window = Window::at("/page", own_thread);
        let page = window.app.active().unwrap();
        let other = window.open("/page2");
        window.load(other, "/page2");
        let tab = window.open("/a.zip");
        window.load(tab, "/a.zip");
        assert_eq!(window.tabs(), ["/page", "/page2"], "own_thread={own_thread}");
        assert_eq!(window.app.active(), Some(other.0), "back to the tab shown before");
        window.select(page);
        window.select(other.0);
        assert_eq!(window.times("/a.zip"), 1, "own_thread={own_thread}");
        assert_eq!(window.saved(1), (vec!["a.zip".to_string()], 0));
    }
}

/// Two tabs opened one after the other: the first is not shown any more when it would load.
#[test]
fn two_files_opened_at_once_are_each_saved_once() {
    let window = Window::at("/page", true);
    let (first, second) = (window.open("/a.zip"), window.open("/b.zip"));
    window.load(first, "/a.zip");
    window.load(second, "/b.zip");
    window.settle();
    assert_eq!(window.tabs(), ["/page"]);
    assert_eq!((window.times("/a.zip"), window.times("/b.zip")), (1, 1));
    assert_eq!(window.saved(2).0, ["a.zip", "b.zip"]);
}

/// A tab restored at start at a file's address, the only one: it is saved once, and the tab goes to the
/// new tab page, in the saved session too.
#[test]
fn a_restored_tab_at_a_file_does_not_save_it_at_every_start() {
    for own_thread in [true, false] {
        let window = Window::at("/a.zip", own_thread);
        assert_eq!(window.tabs(), [crate::NEW_TAB_URL], "own_thread={own_thread}");
        window.view.nav_reload();
        window.settle();
        let restored = window.app.active().unwrap();
        let page = window.open("/page");
        window.load(page, "/page");
        window.select(restored);
        assert_eq!(window.address(), crate::NEW_TAB_URL);
        assert_eq!(window.times("/a.zip"), 1, "own_thread={own_thread}");
        assert_eq!(window.saved(1).0, ["a.zip"]);
        let config = window.app.state.lock().unwrap().config.clone();
        let mut next = crate::AppState::new(config).unwrap();
        next.load_workspace_state().unwrap();
        assert!(next.shell.list_tabs(None).iter().all(|tab| !tab.url.path().ends_with(".zip")), "the next start");
    }
}

/// A connection lost half way is a failed download, not a second request.
#[test]
fn a_file_that_fails_half_way_is_not_asked_for_again() {
    let window = Window::at("/page", true);
    let page = window.app.active().unwrap();
    let other = window.open("/page2");
    window.load(other, "/page2");
    let tab = window.open("/half");
    window.load(tab, "/half");
    window.select(page);
    window.select(other.0);
    assert_eq!(window.saved(1), (vec![], 1), "nothing is left");
    window.settle();
    assert_eq!(window.times("/half"), 1);
    assert_eq!(window.tabs(), ["/page", "/page2"]);
}

/// A page whose own address answers with a file the next time (a form sent to it) stays on screen, and
/// so does its tab.
#[test]
fn a_tab_that_shows_a_page_is_left_alone() {
    for own_thread in [true, false] {
        let window = Window::at("/page", own_thread);
        let tab = window.open("/turns");
        window.load(tab, "/turns");
        window.go(format!("{}/turns", window.base), NavInitiator::Page);
        assert_eq!(window.saved(1).0.len(), 1);
        // The page itself: with another one loaded over it, the tab's address can still be right.
        let shown = window.view.read_for_test("document.title");
        assert!(shown.contains("turns"), "own_thread={own_thread}: {shown:?} is on screen");
        assert_eq!(window.tabs(), ["/page", "/turns"], "own_thread={own_thread}");
        assert_eq!(window.app.active(), Some(tab.0));
    }
}

/// A link to a file is no page and no history entry: Reload loads the page, and there is no way back
/// or forward to the file.
#[test]
fn reload_and_back_after_a_file_are_the_pages() {
    for own_thread in [true, false] {
        let window = Window::at("/page", own_thread);
        window.go(format!("{}/a.zip", window.base), NavInitiator::Page);
        assert_eq!(window.tabs(), ["/page"], "own_thread={own_thread}");
        assert!(window.view.nav_reload());
        window.settle();
        assert_eq!((window.times("/page"), window.times("/a.zip")), (2, 1), "own_thread={own_thread}: Reload");
        assert!(!window.view.nav_back(), "own_thread={own_thread}: the page is the first entry");
        window.go(format!("{}/page2", window.base), NavInitiator::Page);
        assert!(window.view.nav_back());
        window.settle();
        assert_eq!((window.times("/page"), window.times("/a.zip")), (3, 1), "own_thread={own_thread}: Back");
    }
}
