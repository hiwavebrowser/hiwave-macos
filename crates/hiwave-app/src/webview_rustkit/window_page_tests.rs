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
        Self::on_a_in(RustKitView::headless_content(Bounds::new(0, 0, 400, 300)))
    }

    fn on_a_in(view: RustKitView) -> Self {
        let base = server();
        let (state, dir) = state_with_tab(&format!("{base}/a"));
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

/// A request to `/stall` keeps the page's own thread busy for this long, as
/// native code that no stop reaches. Every path the pages asked for is noted.
struct Stall(Duration, Arc<Mutex<Vec<String>>>);

impl rustkit_net::InterceptHandler for Stall {
    fn intercept(&self, request: &rustkit_net::Request) -> rustkit_net::InterceptAction {
        self.1.lock().unwrap().push(request.url.path().to_string());
        if request.url.path() == "/stall" {
            std::thread::sleep(self.0);
        }
        rustkit_net::InterceptAction::Allow
    }
}

/// A window on page A whose thread has just got stuck for `stall`, the paths
/// asked for, and the stuck page's thread.
fn stuck_window(stall: Duration) -> (Window, Arc<Mutex<Vec<String>>>, std::thread::ThreadId) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let mut interceptor = rustkit_net::RequestInterceptor::new();
    interceptor.add_handler(Arc::new(Stall(stall, Arc::clone(&asked))));
    let view = RustKitView::headless_content_with(content_view_builder().request_interceptor(interceptor), Bounds::new(0, 0, 400, 300));
    let mut window = Window::on_a_in(view);
    let thread = page_thread(&window).expect("page A runs");
    window.go("/stall", NavInitiator::Page);
    assert!(window.until(|_| asked.lock().unwrap().iter().any(|path| path == "/stall")));
    (window, asked, thread)
}

fn page_thread(window: &Window) -> Option<std::thread::ThreadId> {
    window.view.content.as_ref().and_then(|thread| thread.page_thread())
}

const STALL: Duration = Duration::from_secs(5);

#[test]
fn an_address_typed_on_a_stuck_page_loads_without_waiting_for_it() {
    let (mut window, asked, thread) = stuck_window(STALL);
    let typed = Instant::now();
    window.go("/b", NavInitiator::Browser);
    assert!(window.until(|w| w.picture() == "blue" && !w.loading));
    assert!(typed.elapsed() < STALL - Duration::from_secs(1), "it waited: {:?}", typed.elapsed());
    window.shows("/b", "page B");
    assert_ne!(page_thread(&window), Some(thread));
    // The page left behind comes back to the same load in its queue, and lets it be.
    window.holds(STALL, |w| w.shows("/b", "page B, once the old page has ended"));
    assert_eq!(asked.lock().unwrap().iter().filter(|path| *path == "/b").count(), 1);
}

#[test]
fn back_and_about_blank_do_not_wait_for_a_stuck_page() {
    let (mut window, _, _) = stuck_window(STALL);
    let back = Instant::now();
    assert!(crate::on_history_step(&window.state, &window.chrome, &window.view, |v| v.nav_back()));
    assert!(window.until(|w| w.picture() == "green" && page_thread(w).is_some() && !*w.view.loading.borrow()));
    window.shows("/a", "page A again");
    assert!(back.elapsed() < STALL - Duration::from_secs(1), "it waited: {:?}", back.elapsed());

    let (mut window, _, thread) = stuck_window(STALL);
    let blank = Instant::now();
    window.go("about:blank", NavInitiator::Browser);
    assert!(window.until(|w| page_thread(w).is_some_and(|now| now != thread) && w.picture() == "blank"));
    assert!(blank.elapsed() < STALL - Duration::from_secs(1), "it waited: {:?}", blank.elapsed());
}

#[test]
fn reload_a_new_tab_and_another_tab_do_not_wait_for_a_stuck_page() {
    type Leave = fn(&mut Window);
    let ways: [(&str, Leave); 3] = [
        ("reload", |w| {
            // The page that got stuck, asked for again, gets stuck again: on a thread of its own.
            assert!(crate::on_history_step(&w.state, &w.chrome, &w.view, |v| v.nav_reload()));
        }),
        ("a new tab", |w| crate::open_new_tab_page(&w.state, &w.view, &w.chrome)),
        ("another tab", |w| {
            let url = format!("{}/b", w.base);
            crate::open_page_tab(&w.state, &url).expect("a tab");
            w.go("/b", NavInitiator::Browser);
        }),
    ];
    for (what, leave) in ways {
        let (mut window, _, thread) = stuck_window(STALL);
        let left = Instant::now();
        leave(&mut window);
        assert!(window.until(|w| page_thread(w).is_some_and(|now| now != thread)), "{what}");
        assert!(left.elapsed() < STALL - Duration::from_secs(1), "{what} waited: {:?}", left.elapsed());
        if what == "another tab" {
            assert!(window.until(|w| w.picture() == "blue" && !w.loading));
            window.shows("/b", what);
        }
    }
}

/// The form is on the stuck page's thread: a new one would ask without it.
#[test]
fn a_form_posted_to_a_new_tab_waits_for_the_stuck_page() {
    let (mut window, _, thread) = stuck_window(Duration::from_secs(2));
    let url = format!("{}/b", window.base);
    let post = rustkit_engine::OpenPost {
        body: b"k=v".to_vec(),
        content_type: "application/x-www-form-urlencoded".into(),
        from: Url::parse(&format!("{}/a", window.base)).unwrap(),
        policy: rustkit_net::ReferrerPolicy::NoReferrer,
    };
    window.view.arm_open_post(&url, post);
    window.go("/b", NavInitiator::Browser);
    assert!(window.until(|w| w.picture() == "blue"));
    assert_eq!(page_thread(&window), Some(thread));
}

#[test]
fn a_load_the_page_started_waits_for_it() {
    let (mut window, _, thread) = stuck_window(Duration::from_secs(2));
    window.go("/b", NavInitiator::Page);
    assert!(window.until(|w| w.picture() == "blue"));
    assert_eq!(page_thread(&window), Some(thread), "the page that started the load is the one that sends it");
}

#[test]
fn a_page_that_is_not_stuck_keeps_its_thread() {
    let mut window = Window::on_a();
    let thread = page_thread(&window).expect("page A runs");
    // Script that never ends stops when the load is asked for.
    window.view.wry_evaluate_script("setTimeout(() => { for (;;) {} }, 0)").unwrap();
    window.holds(Duration::from_millis(100), |_| {});
    window.go("/b", NavInitiator::Browser);
    assert!(window.until(|w| w.picture() == "blue" && !w.loading));
    assert_eq!(page_thread(&window), Some(thread));
}
