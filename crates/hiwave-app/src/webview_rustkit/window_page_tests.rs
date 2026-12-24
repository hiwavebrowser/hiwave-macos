//! The address bar and the tab follow the page the view shows. Headless
//! content views on a local server, driven by the app's own handlers
//! (`navigate_content`, `page_update_events`, `on_tab_page_update`) as the
//! event loop drives them. Run by
//! `cargo test -p hiwave-app --bin hiwave window_page_tests`.

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;
use crate::internal_nav_tests::{active_tab_url, state_with_tab, RecordingChrome};
use crate::{navigate_content, on_tab_page_update, page_update_events, show_document_url, AppState, NavInitiator, UserEvent};

const GREEN: &str = "<body style='margin:0'><div style='width:200px;height:100px;background:#00ff00'></div></body>";
const BLUE: &str = "<body style='margin:0'><div style='width:200px;height:100px;background:#0000ff'></div></body>";

/// A server whose path says how the page answers. A stall keeps the
/// connection open and sends nothing more.
fn server() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let once = Arc::new(std::sync::atomic::AtomicBool::new(false));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let once = Arc::clone(&once);
            std::thread::spawn(move || answer(stream, &once));
        }
    });
    base
}

/// `/once` answers its first request only (`once`: it has).
fn answer(mut stream: std::net::TcpStream, once: &std::sync::atomic::AtomicBool) {
    let mut request = Vec::new();
    let mut buf = [0u8; 2048];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => request.extend_from_slice(&buf[..n]),
        }
    }
    let path = String::from_utf8_lossy(&request).split_whitespace().nth(1).unwrap_or("").to_string();
    let page = |title: &str, rest: &str| format!("<!doctype html><title>{title}</title>{rest}");
    let (head, body, stall) = match path.as_str() {
        "/a" => ("200 OK", page("A", GREEN), false),
        "/b" => ("200 OK", page("B", BLUE), false),
        "/sheet" => ("200 OK", page("S", &format!("<link rel=stylesheet href=/no-answer>{BLUE}")), false),
        "/script" => ("200 OK", page("S", &format!("<script src=/no-answer></script>{BLUE}")), false),
        "/headers" => ("200 OK", String::new(), true),
        "/partial" => ("200 OK", page("P", "<p>some"), true),
        "/once" if !once.swap(true, std::sync::atomic::Ordering::SeqCst) => ("200 OK", page("O", BLUE), false),
        "/no-content" => ("204 No Content", String::new(), false),
        "/broken" => ("500 Internal Server Error", String::new(), false),
        "/repaired" if once.swap(true, std::sync::atomic::Ordering::SeqCst) => ("200 OK", page("R", BLUE), false),
        "/repaired" => ("503 Service Unavailable", String::new(), false),
        "/redirect" => {
            let _ = write!(stream, "HTTP/1.1 302 Found\r\nLocation: /b\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        _ => {
            std::thread::sleep(Duration::from_secs(25));
            return;
        }
    };
    let length = body.len() + if stall { 5000 } else { 0 };
    let _ = write!(stream, "HTTP/1.1 {head}\r\nContent-Type: text/html\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}");
    if stall {
        std::thread::sleep(Duration::from_secs(25));
    }
}

/// One window: a content view shared by the tabs, the app's state and a
/// chrome that records what its bar and loading line were told.
struct Window {
    base: String,
    view: RustKitView,
    state: Arc<Mutex<AppState>>,
    chrome: RecordingChrome,
    bar: String,
    loading: bool,
    _dir: tempfile::TempDir,
}

impl Window {
    /// A window on page A.
    fn on_a() -> Self {
        let base = server();
        let (state, dir) = state_with_tab(&format!("{base}/a"));
        let view = RustKitView::headless_content(Bounds::new(0, 0, 400, 300));
        let mut window =
            Self { base, view, state, chrome: RecordingChrome::default(), bar: String::new(), loading: false, _dir: dir };
        window.go("/a", NavInitiator::Browser);
        assert!(window.until(|w| w.picture() == "green" && !w.loading), "page A did not load");
        window.shows("/a", "page A");
        window
    }

    fn go(&mut self, path: &str, by: NavInitiator) {
        let url = if path.starts_with('/') { format!("{}{path}", self.base) } else { path.to_string() };
        navigate_content(url, by, &self.state, &self.view, &self.chrome);
        self.read_chrome();
    }

    /// A turn of the event loop: the page's reports, handled in order.
    fn turn(&mut self) {
        self.view.process_events();
        self.view.render();
        for event in page_update_events(&self.view, self.view.page_tab()) {
            self.handle(event);
        }
        self.read_chrome();
    }

    fn handle(&mut self, event: UserEvent) {
        match event {
            UserEvent::TabPageUpdate { tab, url, title, settled } => {
                on_tab_page_update(&self.state, &self.chrome, tab, &ChromeUpdates { url, title, settled, ..Default::default() });
            }
            UserEvent::SetLoading(loading) => crate::chrome_loading(&self.chrome, loading),
            UserEvent::UpdateUrl(_) | UserEvent::UpdateActiveTabUrl(_) => panic!("the view has a tab: {event:?}"),
            _ => {}
        }
        self.read_chrome();
    }

    /// The chrome's state messages: `[..."url","\"http://...\""...]`.
    fn read_chrome(&mut self) {
        for script in self.chrome.scripts.borrow_mut().drain(..) {
            let quoted: String = script.chars().filter(|c| *c != '\\').collect();
            if quoted.contains("\"url\"") && !quoted.contains("\"is_active\"") {
                let at = quoted.find(&self.base);
                self.bar = at.map(|at| quoted[at..].chars().take_while(|c| *c != '"').collect()).unwrap_or_default();
            }
            if quoted.contains("\"loading\"") && !quoted.contains("\"is_active\"") {
                self.loading = quoted.contains("true");
            }
        }
    }

    fn until(&mut self, mut done: impl FnMut(&mut Self) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            self.turn();
            if done(self) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        false
    }

    /// `check` holds on every turn for `wait`.
    fn holds(&mut self, wait: Duration, mut check: impl FnMut(&mut Self)) {
        let end = Instant::now() + wait;
        while Instant::now() < end {
            self.turn();
            check(self);
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    fn picture(&self) -> &'static str {
        let list = self.view.latest_commit.borrow().as_ref().and_then(|c| c.list.clone());
        let drawn = list.map(|list| format!("{:?}", list.commands)).unwrap_or_default();
        match (drawn.contains("r: 0, g: 255, b: 0"), drawn.contains("r: 0, g: 0, b: 255")) {
            (true, _) => "green",
            (_, true) => "blue",
            _ => "blank",
        }
    }

    /// The bar and the tab are both at `path`.
    fn shows(&self, path: &str, what: &str) {
        let url = format!("{}{path}", self.base);
        assert_eq!(self.bar, url, "{what}: the bar");
        assert_eq!(active_tab_url(&self.state), url, "{what}: the tab");
    }
}

const HALF_LOADED: [&str; 3] = ["/no-answer", "/headers", "/partial"];

#[test]
fn a_page_started_navigation_keeps_the_address_until_the_new_page_is_there() {
    for path in HALF_LOADED {
        let mut w = Window::on_a();
        w.go(path, NavInitiator::Page);
        assert!(w.loading, "{path}: the loading line starts at once");
        w.holds(Duration::from_millis(1500), |w| {
            w.shows("/a", path);
            assert_eq!(w.picture(), "green", "{path}");
        });
    }
}

#[test]
fn an_address_the_user_gave_shows_at_once_and_the_tab_stays_on_its_page() {
    for path in HALF_LOADED {
        let mut w = Window::on_a();
        w.go(path, NavInitiator::Browser);
        w.holds(Duration::from_millis(1000), |w| {
            assert_eq!(w.bar, format!("{}{path}", w.base));
            assert_eq!(active_tab_url(&w.state), format!("{}/a", w.base), "{path}: the tab");
        });
        // The user turns to the page on screen.
        show_document_url(&w.state, &w.chrome, w.view.page_tab());
        w.read_chrome();
        w.holds(Duration::from_millis(500), |w| w.shows("/a", path));
    }
}

#[test]
fn an_address_whose_page_never_comes_gives_way_to_the_page_on_screen() {
    let mut w = Window::on_a();
    w.go("/no-answer", NavInitiator::Browser);
    w.holds(Duration::from_millis(300), |_| {});
    w.view.stop_load();
    assert!(w.until(|w| w.bar.ends_with("/a")), "stopped: {}", w.bar);
    w.shows("/a", "stopped");
    w.go("/no-content", NavInitiator::Browser);
    assert!(w.until(|w| !w.loading), "/no-content never ended");
    w.shows("/a", "/no-content");
}

impl Window {
    /// What the page's text says, once it says `want`.
    fn says(&mut self, want: &str) -> bool {
        let mut asked = self.view.eval_answer("document.body.textContent");
        self.until(|w| match asked.try_recv() {
            Ok(Ok(text)) if text.contains(want) => true,
            Ok(_) | Err(oneshot::error::TryRecvError::Closed) => {
                asked = w.view.eval_answer("document.body.textContent");
                false
            }
            Err(oneshot::error::TryRecvError::Empty) => false,
        })
    }

    /// Press the page's Reload and do what the app does with it.
    fn press_reload(&mut self) {
        let _ = self.view.eval_answer("document.getElementById('reload').click()");
        let mut asked = None;
        assert!(self.until(|w| { asked = w.view.take_script_navigation(); asked.is_some() }), "Reload asked for nothing");
        let event = crate::script_navigation_event(&self.view, asked.unwrap().0);
        assert!(matches!(event, UserEvent::Reload), "{event:?}");
        assert!(crate::on_history_step(&self.state, &self.chrome, &self.view, |v| v.nav_reload()));
        self.read_chrome();
    }
}

/// A load that fails shows our page about it, at the address that failed,
/// whoever started it; Back returns to the page before.
#[test]
fn a_failed_load_shows_its_address_and_why() {
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    for by in [NavInitiator::Page, NavInitiator::Browser] {
        for (path, why) in [("/broken".to_string(), "HTTP 500"), (format!("http://{closed}/closed"), "could not connect")] {
            let mut w = Window::on_a();
            w.go(&path, by);
            assert!(w.says(why), "{path} {by:?}: no reason on the page");
            assert!(w.until(|w| w.picture() != "green"), "{path} {by:?}: the page before is still drawn");
            let url = if path.starts_with('/') { format!("{}{path}", w.base) } else { path.clone() };
            assert_eq!(active_tab_url(&w.state), url, "{by:?}: the tab");
            assert!(crate::on_history_step(&w.state, &w.chrome, &w.view, |v| v.nav_back()));
            assert!(w.until(|w| w.picture() == "green" && !w.loading), "{path} {by:?}: Back");
            w.shows("/a", "Back");
        }
    }
}

/// Reload on that page loads the address again, in the same history entry,
/// also when it fails once more.
#[test]
fn reload_on_the_page_about_a_failed_load_tries_again() {
    let mut w = Window::on_a();
    w.go("/broken", NavInitiator::Page);
    assert!(w.says("HTTP 500"));
    w.press_reload();
    assert!(w.until(|w| w.view.asks_failed_page_again(&format!("{}/broken", w.base))), "it did not fail again");
    assert!(w.says("HTTP 500"));
    w.shows("/broken", "the second failure");
    assert!(crate::on_history_step(&w.state, &w.chrome, &w.view, |v| v.nav_back()));
    assert!(w.until(|w| w.picture() == "green" && !w.loading), "one Back returns to page A");

    let mut w = Window::on_a();
    w.go("/repaired", NavInitiator::Page);
    assert!(w.says("HTTP 503"));
    w.press_reload();
    assert!(w.until(|w| w.picture() == "blue" && !w.loading), "the page that works again");
    w.shows("/repaired", "it works again");
}

/// The page about a failed load is ours: nothing of the site's, no way to
/// act as it.
#[test]
fn the_page_about_a_failed_load_is_not_the_sites() {
    let mut w = Window::on_a();
    w.go("/broken", NavInitiator::Page);
    assert!(w.says("HTTP 500"));
    let mut asked = w.view.eval_answer("location.href + ' ' + document.cookie + ' ' + typeof window.ipc + ' ' + document.scripts.length");
    let mut said = None;
    assert!(w.until(|_| { said = asked.try_recv().ok(); said.is_some() }));
    let said = said.unwrap().expect("an answer");
    assert!(said.contains("about:blank  undefined 0"), "{said}");
}

#[test]
fn a_page_that_moves_on_takes_the_place_of_the_users_address() {
    let mut w = Window::on_a();
    w.go("/no-answer", NavInitiator::Browser);
    w.go("/headers", NavInitiator::Page);
    w.holds(Duration::from_millis(500), |w| w.shows("/a", "the page moved on"));
}

#[test]
fn the_address_is_the_new_pages_once_it_is_there() {
    for by in [NavInitiator::Page, NavInitiator::Browser] {
        for path in ["/b", "/redirect"] {
            let mut w = Window::on_a();
            w.go(path, by);
            assert!(w.until(|w| w.picture() == "blue" && !w.loading), "{path} {by:?}");
            w.shows("/b", path);
        }
    }
}

/// One view for every tab: it is empty from the switch until the tab's own
/// page is there, and the tab left behind loads again when it is shown.
#[test]
fn a_view_that_goes_to_another_tab_leaves_the_page_it_showed() {
    let mut w = Window::on_a();
    let first = w.view.page_tab().unwrap();
    let slow = format!("{}/no-answer", w.base);
    crate::open_page_tab(&w.state, &slow).expect("a tab");
    w.go("/no-answer", NavInitiator::Page);
    assert_eq!(w.picture(), "blank", "the first tab's picture");
    assert_ne!(w.view.page_tab(), Some(first));
    let mut said = w.view.eval_answer("location.href");
    let base = w.base.clone();
    w.holds(Duration::from_millis(1000), |w| {
        w.shows("/no-answer", "the second tab");
        assert_eq!(w.picture(), "blank");
        if let Ok(Ok(answer)) = said.try_recv() {
            assert!(!answer.contains(&base), "the first tab's document answered: {answer}");
        }
    });
    let mut s = w.state.lock().unwrap();
    s.shell.set_active_tab(hiwave_core::types::TabId(first)).expect("the first tab");
    drop(s);
    w.go("/a", NavInitiator::Browser);
    assert!(w.until(|w| w.picture() == "green" && !w.loading), "the first tab's page");
    w.shows("/a", "back on the first tab");
}

/// What a tab's page said before another tab was selected goes to its own.
#[test]
fn a_late_report_reaches_the_tab_it_came_from() {
    let mut w = Window::on_a();
    w.go("/b", NavInitiator::Page);
    let mut late = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !late.iter().any(|e| matches!(e, UserEvent::TabPageUpdate { url: Some(url), .. } if url.ends_with("/b"))) {
        assert!(Instant::now() < deadline, "page B did not report");
        w.view.process_events();
        late.extend(page_update_events(&w.view, w.view.page_tab()));
        std::thread::sleep(Duration::from_millis(4));
    }
    let first = w.view.page_tab().unwrap();
    crate::open_page_tab(&w.state, &format!("{}/no-answer", w.base)).expect("a tab");
    for event in late {
        w.handle(event);
    }
    let of = |w: &Window, id| w.state.lock().unwrap().shell.get_tab(hiwave_core::types::TabId(id)).unwrap().url.to_string();
    assert_eq!(active_tab_url(&w.state), format!("{}/no-answer", w.base), "the second tab");
    assert_eq!(of(&w, first), format!("{}/b", w.base), "the first tab");
}

/// Leaving a page that is still loading, whatever it waits for: the next
/// page is there soon, and nothing of the one before comes after it.
#[test]
fn the_last_navigation_wins_whatever_the_one_before_waits_for() {
    for slow in ["/no-answer", "/headers", "/partial", "/sheet", "/script"] {
        for by in [NavInitiator::Browser, NavInitiator::Page] {
            let mut w = Window::on_a();
            w.go(slow, NavInitiator::Browser);
            w.holds(Duration::from_millis(400), |_| {});
            w.go("/headers", by);
            w.go("/b", by);
            assert!(w.until(|w| w.picture() == "blue" && !w.loading), "{slow} {by:?}: page B waited");
            w.holds(Duration::from_millis(500), |w| {
                w.shows("/b", slow);
                assert_eq!(w.picture(), "blue", "{slow} {by:?}");
            });
        }
    }
}

#[test]
fn a_press_or_a_key_uses_the_page_and_the_pointer_passing_does_not() {
    use rustkit_viewhost::{InputKind, PointerInput};
    let uses = |input, down| {
        let press = rustkit_viewhost::PendingClick { x: 1.0, y: 1.0, down, input, clicks: 1, shift: false };
        crate::uses_page(&InputKind::Pointer(press))
    };
    assert!(uses(PointerInput::Button, true) && uses(PointerInput::Secondary, true));
    assert!(!uses(PointerInput::Button, false) && !uses(PointerInput::Move, false) && !uses(PointerInput::Leave, false));
}

/// Back, Forward and Reload start a load of their own: the address the user
/// gave before is not where the view is going.
#[test]
fn a_history_step_ends_an_address_on_its_way() {
    let steps: [(&str, fn(&RustKitView) -> bool); 2] = [("back", |v| v.nav_back()), ("reload", |v| v.nav_reload())];
    for (name, step) in steps {
        let mut w = Window::on_a();
        w.go("/once", NavInitiator::Page);
        assert!(w.until(|w| w.picture() == "blue" && !w.loading), "{name}: the page");
        w.go("/no-answer", NavInitiator::Browser);
        w.holds(Duration::from_millis(300), |_| {});
        assert!(w.bar.ends_with("/no-answer"), "{name}: {}", w.bar);
        // The same page again, which does not answer this time.
        assert!(crate::on_history_step(&w.state, &w.chrome, &w.view, step), "{name}");
        w.read_chrome();
        w.holds(Duration::from_millis(500), |w| w.shows("/once", name));
    }
}

#[test]
fn an_address_that_is_no_url_leaves_the_page_and_its_address() {
    let mut w = Window::on_a();
    w.go("/no-answer", NavInitiator::Browser);
    w.go("http://[bad", NavInitiator::Browser);
    w.shows("/a", "not a URL");
}

/// A tab whose address loads nothing is empty in the shared view, and what
/// the earlier tab's page still had to say does not reach it.
#[test]
fn a_tab_with_nothing_to_load_does_not_keep_the_page_before_it() {
    for address in ["data:text/html,x", "about:other"] {
        let mut w = Window::on_a();
        w.go("/b", NavInitiator::Page);
        std::thread::sleep(Duration::from_millis(500));
        crate::open_page_tab(&w.state, "about:blank").expect("a tab");
        w.go(address, NavInitiator::Browser);
        w.holds(Duration::from_millis(500), |w| {
            assert_eq!(w.picture(), "blank", "{address}");
            assert_eq!(active_tab_url(&w.state), "about:blank", "{address}");
        });
    }
}

#[test]
fn a_reload_is_a_visit() {
    let mut w = Window::on_a();
    let tab = hiwave_core::types::TabId(w.view.page_tab().unwrap());
    let visited = |w: &Window| w.state.lock().unwrap().shell.get_tab(tab).unwrap().last_visited;
    w.state.lock().unwrap().shell.get_tab_mut(tab).unwrap().last_visited = None;
    assert!(crate::on_history_step(&w.state, &w.chrome, &w.view, |v| v.nav_reload()));
    assert!(w.until(|w| visited(w).is_some()), "the reload did not count");
}

#[test]
fn an_emptied_view_has_no_accessibility_tree() {
    let mut w = Window::on_a();
    w.view.set_accessibility(true);
    assert!(w.until(|w| w.view.accessibility.borrow().is_some()), "page A has a tree");
    crate::open_page_tab(&w.state, &format!("{}/no-answer", w.base)).expect("a tab");
    w.go("/no-answer", NavInitiator::Page);
    w.holds(Duration::from_millis(500), |w| assert!(w.view.accessibility.borrow().is_none()));
}
