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

/// `/once` and `/cut` answer their first request only (`once`: it has): then
/// one says nothing more and the other hangs up. Nothing is kept in the cache.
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
        "/once" | "/cut" if !once.swap(true, std::sync::atomic::Ordering::SeqCst) => ("200 OK", page("O", BLUE), false),
        "/cut" => return,
        "/no-content" => ("204 No Content", String::new(), false),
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
    let _ = write!(stream, "HTTP/1.1 {head}\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}");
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
    /// Whether the chrome's Back and Forward buttons work.
    buttons: (bool, bool),
    _dir: tempfile::TempDir,
}

impl Window {
    /// A window on page A.
    fn on_a() -> Self {
        let base = server();
        let (state, dir) = state_with_tab(&format!("{base}/a"));
        let view = RustKitView::headless_content(Bounds::new(0, 0, 400, 300));
        let mut window = Self {
            base,
            view,
            state,
            chrome: RecordingChrome::default(),
            bar: String::new(),
            loading: false,
            buttons: (false, false),
            _dir: dir,
        };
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
            UserEvent::NavigationStateChanged { can_go_back, can_go_forward } => self.buttons = (can_go_back, can_go_forward),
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
        let deadline = Instant::now() + crate::HELD_LIMIT;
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
    for path in ["/no-content", "http://127.0.0.1:9/refused"] {
        w.go(path, NavInitiator::Browser);
        assert!(w.until(|w| !w.loading), "{path} never ended");
        w.shows("/a", path);
    }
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
    let deadline = Instant::now() + crate::HELD_LIMIT;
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
        assert!(crate::on_history_step(&w.state, &w.chrome, &w.view, step), "{name}");
        w.read_chrome();
        w.shows("/once", name);
        // Back is from the page on screen. Reload asks for the address again.
        if name == "back" {
            assert!(w.until(|w| w.picture() == "green" && !w.loading), "{name}: page A");
            w.shows("/a", name);
        }
    }
}

/// The person's own Reload gives the page the keyboard (`page_takes_keyboard`); a Back with nowhere to go gives it to
/// nobody.
#[test]
fn a_step_that_starts_decides_who_has_the_keyboard() {
    use crate::address_bar::{on_step_event, HistoryStep};
    let mut w = Window::on_a();
    w.read_chrome();
    let released = |w: &Window| w.chrome.scripts.borrow().iter().any(|s| s == crate::RELEASE_ADDRESS_BAR_JS);
    w.chrome.scripts.borrow_mut().clear();
    on_step_event(&w.state, &w.chrome, &w.view, HistoryStep::Back);
    assert!(w.chrome.scripts.borrow().is_empty(), "{:?}", w.chrome.scripts.borrow());
    on_step_event(&w.state, &w.chrome, &w.view, HistoryStep::Reload);
    assert!(released(&w));
}

fn step(w: &mut Window, step: fn(&RustKitView) -> bool) -> bool {
    let started = crate::on_history_step(&w.state, &w.chrome, &w.view, step);
    w.read_chrome();
    started
}

fn arrives(w: &mut Window, path: &str, what: &str) {
    let url = format!("{}{path}", w.base);
    assert!(w.until(|w| w.bar == url && active_tab_url(&w.state) == url && !w.loading), "{what}: at {}", w.bar);
    w.shows(path, what);
}

/// The user selects tab `id`.
fn select(w: &mut Window, id: hiwave_core::types::TabId) {
    let answer = crate::ipc::commands::handle_message(&w.state, crate::IpcMessage::ActivateTab { id: id.0.to_string() });
    assert!(matches!(answer, crate::ipc::IpcResponse::Success { .. }), "{answer:?}");
    crate::show_selected_tab_view(&w.state, &w.view, &w.chrome, id.0, |_| false);
    w.read_chrome();
}

#[test]
fn back_and_forward_stay_in_the_tab() {
    use crate::webview::IWebContent as _;
    let mut w = Window::on_a();
    let first = hiwave_core::types::TabId(w.view.page_tab().unwrap());
    w.go("/b", NavInitiator::Page);
    arrives(&mut w, "/b", "the first tab");
    let second = crate::open_page_tab(&w.state, &format!("{}/a", w.base)).expect("a tab");
    w.go("/a", NavInitiator::Browser);
    arrives(&mut w, "/a", "the second tab");
    assert!(!w.view.can_go_back() && !step(&mut w, |v| v.nav_back()), "the first tab's pages");
    w.go("/redirect", NavInitiator::Browser);
    arrives(&mut w, "/b", "the second tab, sent on");
    // Selected again, each tab is where it was, and has been where it had.
    select(&mut w, first);
    arrives(&mut w, "/b", "the first tab again");
    assert!(!w.view.can_go_forward(), "nothing is ahead");
    assert!(step(&mut w, |v| v.nav_back()));
    arrives(&mut w, "/a", "back in the first tab");
    assert!(!w.view.can_go_back() && w.view.can_go_forward());
    select(&mut w, second);
    arrives(&mut w, "/b", "the second tab again");
    assert!(step(&mut w, |v| v.nav_back()));
    arrives(&mut w, "/a", "back in the second tab");
    assert!(!w.view.can_go_back());
}

#[test]
fn an_address_whose_page_never_came_is_nowhere_to_go_back_to() {
    use crate::webview::IWebContent as _;
    for path in ["/no-answer", "/no-content"] {
        let mut w = Window::on_a();
        w.go(path, NavInitiator::Browser);
        w.holds(Duration::from_millis(300), |_| {});
        w.view.stop_load();
        assert!(!w.view.can_go_back(), "{path}");
        w.go("/b", NavInitiator::Browser);
        arrives(&mut w, "/b", path);
        assert!(step(&mut w, |v| v.nav_back()), "{path}");
        arrives(&mut w, "/a", path);
        assert!(!w.view.can_go_back(), "{path}");
    }
}

/// The buttons go by where a Back leads, and by the page on screen again when
/// that Back ends without its page.
#[test]
fn the_buttons_follow_a_step_that_ends_without_its_page() {
    for path in ["/once", "/cut"] {
        let mut w = Window::on_a();
        w.go("/b", NavInitiator::Browser);
        arrives(&mut w, "/b", "page B");
        // The entry before the last one answers no second time.
        w.go(path, NavInitiator::Browser);
        arrives(&mut w, path, "the page that comes once");
        w.go("/a", NavInitiator::Browser);
        arrives(&mut w, "/a", "the last page");
        assert!(w.until(|w| w.buttons == (true, false)), "{path}: {:?}", w.buttons);
        assert!(step(&mut w, |v| v.nav_back()), "{path}");
        if path == "/once" {
            assert!(w.until(|w| w.buttons == (true, true)), "on its way: {:?}", w.buttons);
            assert!(w.view.stop_load());
        }
        assert!(w.until(|w| !w.view.page_loading() && w.buttons == (true, false)), "{path}: {:?}", w.buttons);
        w.shows("/a", path);
    }
}

/// Reload while another page is on its way, or after it did not come, is the
/// page on screen again: it stays the entry it was.
#[test]
fn a_reload_is_the_entry_of_the_page_it_loads() {
    for stopped in [false, true] {
        for back in [false, true] {
            let mut w = Window::on_a();
            w.go("/once", NavInitiator::Browser);
            arrives(&mut w, "/once", "the page that comes once");
            w.go("/b", NavInitiator::Browser);
            arrives(&mut w, "/b", "page B");
            if back {
                assert!(step(&mut w, |v| v.nav_back()));
            } else {
                w.go("/no-answer", NavInitiator::Browser);
            }
            w.holds(Duration::from_millis(300), |_| {});
            if stopped {
                assert!(w.view.stop_load());
                w.holds(Duration::from_millis(100), |_| {});
            }
            let what = format!("back {back}, stopped {stopped}");
            assert!(step(&mut w, |v| v.nav_reload()), "{what}");
            assert!(w.until(|w| !w.view.page_loading() && w.buttons == (true, false)), "{what}: {:?}", w.buttons);
            w.shows("/b", &what);
            let list = w.view.history.borrow();
            assert_eq!(list.shown.paths(), (vec!["/a", "/once", "/b"], 2), "{what}");
        }
    }
}

/// The address of the page on screen, given again.
#[test]
fn a_page_loaded_again_is_one_entry() {
    use crate::webview::IWebContent as _;
    let mut w = Window::on_a();
    w.go("/b", NavInitiator::Browser);
    arrives(&mut w, "/b", "page B");
    for by in [NavInitiator::Browser, NavInitiator::Page] {
        w.go("/b", by);
        assert!(w.until(|w| !w.loading), "{by:?}");
    }
    assert!(step(&mut w, |v| v.nav_back()));
    arrives(&mut w, "/a", "back");
    assert!(!w.view.can_go_back());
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

/// Page A says a title, takes the focus, asks for a menu, to go to page B and to close its tab. The window
/// has heard nothing of it when the last tab closes, and hears nothing of it after.
#[test]
fn nothing_of_an_unloaded_page_comes_back() {
    let w = Window::on_a();
    let view = &w.view;
    let _ = view.take_chrome_updates();
    view.set_close_rights(true);
    view.secondary_down(20.0, 20.0);
    let mut said = view.eval_answer(
        "document.title = 'late'; var f = document.body.appendChild(document.createElement('input')); f.focus(); \
         window.close(); location.href = '/b'; 'said'",
    );
    let deadline = Instant::now() + crate::HELD_LIMIT;
    while said.try_recv().is_err() {
        assert!(Instant::now() < deadline, "the page never answered");
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(300));
    view.unload_to_blank();
    let mut told = ChromeUpdates::default();
    let end = Instant::now() + Duration::from_millis(500);
    while Instant::now() < end {
        view.process_events();
        let updates = view.take_chrome_updates();
        told.url = updates.url.or(told.url);
        told.title = updates.title.or(told.title);
        assert_eq!(view.take_script_navigation(), None);
        assert_eq!(view.take_context_menu(), None);
        assert!(!view.take_close_request());
        assert!(!view.page_focused.get() && !view.page_text_focused.get(), "the focus");
        assert_eq!(w.picture(), "blank");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!((told.url.as_deref(), told.title.as_deref()), (Some(""), Some("")));
    assert_eq!((view.current_url.borrow().clone(), view.current_title.borrow().clone()), (None, None));
    // The next page's own reports do come.
    view.wry_load_url(&format!("{}/b", w.base)).unwrap();
    let deadline = Instant::now() + crate::HELD_LIMIT;
    while w.picture() != "blue" || view.current_title.borrow().as_deref() != Some("B") {
        assert!(Instant::now() < deadline, "page B never came");
        view.process_events();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Back in the tab opened after the last one closed does not lead to the closed tab's pages; a tab that is still
/// open (moved to another workspace) has its own again.
#[test]
fn an_unloaded_view_does_not_go_back_to_the_closed_tabs_pages() {
    use crate::webview::IWebContent as _;
    for closed in [true, false] {
        let mut w = Window::on_a();
        w.go("/b", NavInitiator::Browser);
        arrives(&mut w, "/b", "page B");
        assert!(w.view.can_go_back());
        let tab = w.view.page_tab().unwrap();
        if closed {
            w.state.lock().unwrap().close_tab(hiwave_core::types::TabId(tab)).unwrap();
        }
        w.view.unload_to_blank();
        assert!(!w.view.can_go_back(), "closed {closed}: no tab");
        w.view.set_storage_tab(tab + 1);
        assert!(!w.view.can_go_back(), "closed {closed}: another tab");
        w.view.set_storage_tab(tab);
        assert_eq!(w.view.can_go_back(), !closed, "closed {closed}: the tab");
    }
}

/// The page's thread is asked for `/panic`, says so, and breaks once it is let go.
#[derive(Default)]
struct Breaks {
    asked: std::sync::atomic::AtomicBool,
    go: std::sync::atomic::AtomicBool,
}

impl rustkit_net::InterceptHandler for Breaks {
    fn intercept(&self, request: &rustkit_net::Request) -> rustkit_net::InterceptAction {
        use std::sync::atomic::Ordering::SeqCst;
        if request.url.path() == "/panic" {
            self.asked.store(true, SeqCst);
            while !self.go.load(SeqCst) {
                std::thread::sleep(Duration::from_millis(2));
            }
            panic!("page code panics (test)");
        }
        rustkit_net::InterceptAction::Allow
    }
}

/// The page of a closed last tab breaks: its view stays empty, and the next page has a new thread.
#[test]
fn a_page_that_breaks_once_it_is_unloaded_shows_no_error_page() {
    use std::sync::atomic::Ordering::SeqCst;
    let breaks = Arc::new(Breaks::default());
    let mut interceptor = rustkit_net::RequestInterceptor::new();
    interceptor.add_handler(breaks.clone());
    let view = RustKitView::headless_content_with(content_view_builder().request_interceptor(interceptor), Bounds::new(0, 0, 400, 300));
    let base = server();
    let wait_for = |what: &str, done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + crate::EVENT_LIMIT;
        while !done() {
            assert!(Instant::now() < deadline, "never: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    view.wry_load_url(&format!("{base}/panic")).unwrap();
    wait_for("the page was asked for", &|| breaks.asked.load(SeqCst));
    view.unload_to_blank();
    breaks.go.store(true, SeqCst);
    wait_for("the page broke", &|| view.content.as_ref().unwrap().failure().is_some());
    for _ in 0..40 {
        view.process_events();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!((view.current_url.borrow().clone(), view.recovery.failed_url.borrow().clone()), (None, None));
    assert!(!view.nav_reload(), "Reload has no page");
    view.wry_load_url(&format!("{base}/b")).unwrap();
    wait_for("page B", &|| {
        view.process_events();
        view.current_title.borrow().as_deref() == Some("B")
    });
}
