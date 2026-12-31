//! MULTI-VIEW-TABS VT1 (`docs/plans/VIEW-PER-TAB.md` section 11): switching
//! tabs keeps the page (scroll, a form value, script state), each page's
//! reports reach its own tab, and closing a tab drops its view.
//!
//! These drive [`TabViews`] as the event loop does (`activate` on the
//! selected tab, a load when it asks for one, `retain` after a close), on
//! headless content views: the content thread (the app's default) and the
//! inline page (`HIWAVE_CONTENT_THREAD=0`). Run by the app crate's suite
//! (`cargo test -p hiwave-app --bin hiwave tab_views_tests`), three times in
//! the batch gate.

use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use hiwave_core::types::TabId;
use rustkit_viewhost::Bounds;

use crate::tab_views::{apply_page_update, Activation, FindState, TabViews};
use crate::webview_rustkit::RustKitView;
use crate::EVENT_LIMIT;
use crate::UnifiedContentWebView;

mod empty_workspace_tests;

#[derive(Debug, Clone, Copy)]
enum Mode {
    ContentThread,
    Inline,
}

const MODES: [Mode; 2] = [Mode::ContentThread, Mode::Inline];

fn make(mode: Mode) -> Arc<UnifiedContentWebView> {
    let bounds = Bounds::new(0, 0, 800, 600);
    let view = match mode {
        Mode::ContentThread => RustKitView::headless_content(bounds),
        Mode::Inline => RustKitView::headless(bounds),
    };
    Arc::new(UnifiedContentWebView::RustKit(Arc::new(view)))
}

/// [`make`] on a jar the test shares between its views.
fn make_in(mode: Mode, jar: &Arc<rustkit_net::CookieJar>) -> Arc<UnifiedContentWebView> {
    let bounds = Bounds::new(0, 0, 800, 600);
    let view = RustKitView::headless_in_jar(bounds, Arc::clone(jar), matches!(mode, Mode::ContentThread));
    Arc::new(UnifiedContentWebView::RustKit(Arc::new(view)))
}

fn rk(content: &UnifiedContentWebView) -> &RustKitView {
    match content {
        UnifiedContentWebView::RustKit(view) => view,
        _ => unreachable!("a RustKit view"),
    }
}

/// A tall page with a text field, a script counter and `name` as its title.
fn page(name: &str) -> String {
    format!(
        "<title>{name}</title><body style='margin:0'><input id=f>\
         <div style='height:5000px'></div><script>window.counter = 0;</script></body>"
    )
}

fn load(content: &UnifiedContentWebView, html: &str) {
    let view = rk(content);
    view.load_html_internal(html).expect("load");
    let deadline = Instant::now() + EVENT_LIMIT;
    while view.step_load() {
        assert!(Instant::now() < deadline, "the page did not load");
    }
}

/// `expr` read as a string, whichever way the view quotes it.
fn read(content: &UnifiedContentWebView, expr: &str) -> String {
    let raw = rk(content).read_for_test(&format!("String({expr})"));
    let raw = raw.strip_prefix("String(").and_then(|r| r.strip_suffix(')')).unwrap_or(&raw);
    raw.trim_matches('"').to_string()
}

/// Select `tab` as the event loop does: show it, and load its page when the
/// activation asks for a load.
fn select(views: &mut TabViews, tab: TabId, mode: Mode, html: &str) -> Activation {
    let activation = views.activate(tab, || Some(make(mode)));
    if activation == (Activation::Shown { load: true }) {
        load(&views.active_content(), html);
        views.mark_loaded(tab);
    }
    activation
}

/// Two tabs: `a` shown and loaded with its page, then `b` selected (a new
/// view, loaded). Returns the views with `b` shown.
fn two_tabs(mode: Mode, a: TabId, b: TabId) -> TabViews {
    let mut views = TabViews::new(true, Some(a), make(mode));
    load(&views.active_content(), &page("A"));
    views.mark_loaded(a);
    let a_view = views.active_content();
    assert_eq!(read(&a_view, "document.title"), "A", "{mode:?}");
    assert_eq!(select(&mut views, b, mode, &page("B")), Activation::Shown { load: true }, "{mode:?}");
    views
}

#[test]
fn switching_tabs_keeps_scroll_form_value_and_script_state() {
    for mode in MODES {
        let (a, b) = (TabId(9101), TabId(9102));
        let mut views = TabViews::new(true, Some(a), make(mode));
        load(&views.active_content(), &page("A"));
        views.mark_loaded(a);
        let page_a = views.active_content();
        rk(&page_a).read_for_test(
            "window.scrollTo(0, 1200); document.getElementById('f').value = 'typed'; window.counter = 41; 'ok'",
        );
        assert_eq!(read(&page_a, "window.scrollY"), "1200", "{mode:?}: the page scrolls");

        assert_eq!(select(&mut views, b, mode, &page("B")), Activation::Shown { load: true }, "{mode:?}");
        assert_eq!(read(&views.active_content(), "document.title"), "B", "{mode:?}");

        assert_eq!(
            select(&mut views, a, mode, &page("A")),
            Activation::Shown { load: false },
            "{mode:?}: tab A's page is still there, nothing to load"
        );
        let shown = views.active_content();
        assert!(Arc::ptr_eq(&shown, &page_a), "{mode:?}: tab A shows its own view again");
        assert_eq!(read(&shown, "window.scrollY"), "1200", "{mode:?}: scroll kept");
        assert_eq!(read(&shown, "document.getElementById('f').value"), "typed", "{mode:?}: form value kept");
        assert_eq!(read(&shown, "++window.counter"), "42", "{mode:?}: script state kept");
    }
}

#[test]
fn only_the_shown_tab_is_visible_to_its_page() {
    for mode in MODES {
        let (a, b) = (TabId(9111), TabId(9112));
        let mut views = two_tabs(mode, a, b);
        let page_b = views.active_content();
        assert_eq!(select(&mut views, a, mode, &page("A")), Activation::Shown { load: false }, "{mode:?}");
        let page_a = views.active_content();
        assert!(rk(&page_a).page_visible(), "{mode:?}: the shown tab's page is visible");
        assert!(!rk(&page_b).page_visible(), "{mode:?}: the other tab's page is hidden");
    }
}

/// The page's reports (title, URL) go to the tab whose page sent them, not
/// to whichever tab is shown. Content thread only: the inline page drops
/// these events today (plan section 1.3).
#[test]
fn a_background_pages_title_reaches_its_own_tab() {
    let dir = tempfile::tempdir().expect("temp dir");
    let config = crate::state::AppConfig {
        data_dir: dir.path().to_path_buf(),
        download_dir: dir.path().join("downloads"),
        ..Default::default()
    };
    let mut state = crate::AppState::new(config).expect("app state");
    let mut tab = |url: &str| {
        let ws = state.shell.get_active_workspace().map(|w| w.id).expect("workspace");
        let info = hiwave_core::types::TabInfo {
            id: TabId::new(),
            url: url::Url::parse(url).unwrap(),
            title: None,
            favicon: None,
            workspace_id: ws,
            suspended: false,
            loading: false,
            locked: false,
            last_visited: None,
        };
        state.shell.create_tab(info).expect("tab")
    };
    let (a, b) = (tab("http://127.0.0.1/a"), tab("http://127.0.0.1/b"));

    let views = two_tabs(Mode::ContentThread, a, b);
    let _ = views.take_updates();
    let page_a = views
        .background()
        .into_iter()
        .find(|(tab, _)| *tab == a)
        .map(|(_, content)| content)
        .expect("tab A keeps a live view in the background");
    rk(&page_a).read_for_test("document.title = 'A renamed'; 'ok'");

    let deadline = Instant::now() + EVENT_LIMIT;
    let updates = loop {
        let updates = views.take_updates();
        if updates.iter().any(|(_, u)| u.title.as_deref() == Some("A renamed")) {
            break updates;
        }
        assert!(Instant::now() < deadline, "no title report from tab A's page");
        std::thread::sleep(Duration::from_millis(5));
    };
    for (tab, update) in &updates {
        if update.title.as_deref() == Some("A renamed") {
            assert_eq!(*tab, a, "the report is tagged with the tab whose page sent it");
            assert!(apply_page_update(&mut state, *tab, update));
        }
    }
    assert_eq!(state.shell.get_tab(a).and_then(|t| t.title.clone()).as_deref(), Some("A renamed"));
    assert_ne!(state.shell.get_tab(b).and_then(|t| t.title.clone()).as_deref(), Some("A renamed"));
}

#[test]
fn closing_a_tab_drops_its_view() {
    for mode in MODES {
        let (a, b) = (TabId(9121), TabId(9122));
        let mut views = two_tabs(mode, a, b);
        let page_a: Weak<UnifiedContentWebView> = views
            .background()
            .into_iter()
            .find(|(tab, _)| *tab == a)
            .map(|(_, content)| Arc::downgrade(&content))
            .expect("tab A keeps a live view in the background");
        assert_eq!(views.live_count(), 2, "{mode:?}");

        // Tab A closes (the shell no longer has it).
        let dropped = views.retain(|tab| tab != a);
        assert_eq!(dropped, vec![a], "{mode:?}");
        assert_eq!(views.live_count(), 1, "{mode:?}");
        assert!(page_a.upgrade().is_none(), "{mode:?}: tab A's view is gone");
        // The shown tab is untouched.
        assert_eq!(read(&views.active_content(), "document.title"), "B", "{mode:?}");
    }
}

/// `views` after a turn of the event loop (`reconcile_tab_views`): the view on screen.
fn turn(views: &std::cell::RefCell<TabViews>, state: &Arc<std::sync::Mutex<crate::AppState>>) -> Arc<UnifiedContentWebView> {
    let chrome = crate::internal_nav_tests::RecordingChrome::default();
    crate::reconcile_tab_views(views, state, || Some(make(Mode::ContentThread)), &chrome)
}

/// Closing the shown tab shows the next one's own live page, not the closed one's view loaded again; a next tab
/// that was never shown gets a view of its own.
#[test]
fn closing_the_shown_tab_leaves_the_next_one_its_own_view() {
    for next_is_live in [true, false] {
        let (state, _dir) = crate::internal_nav_tests::state_with_tab("http://127.0.0.1/a");
        let a = state.lock().unwrap().shell.get_active_tab().unwrap().id;
        let first = make(Mode::ContentThread);
        load(&first, &page("A"));
        let views = std::cell::RefCell::new(TabViews::new(true, next_is_live.then_some(a), Arc::clone(&first)));
        if next_is_live {
            assert_eq!(read(&first, "window.counter = 41"), "41");
        }
        let b = crate::open_page_tab(&state, "http://127.0.0.1/b").expect("tab B");
        let page_b = turn(&views, &state);
        load(&page_b, &page("B"));
        views.borrow_mut().mark_loaded(b);
        assert_eq!(Arc::ptr_eq(&page_b, &first), !next_is_live, "the startup view goes to the first tab shown");

        state.lock().unwrap().close_tab(b).unwrap();
        let shown = turn(&views, &state);
        assert_eq!(views.borrow().active_tab(), Some(a));
        assert_eq!(views.borrow().live_count(), 1);
        assert!(!Arc::ptr_eq(&shown, &page_b), "live {next_is_live}: the closed tab's view");
        assert_eq!(views.borrow_mut().take_fresh(a), !next_is_live, "live {next_is_live}: whether it loads");
        assert!(rk(&shown).page_visible());
        if next_is_live {
            assert!(Arc::ptr_eq(&shown, &first));
            assert_eq!(read(&shown, "window.counter"), "41", "its page was not loaded again");
        }
        drop(first);
        assert_eq!(Arc::strong_count(&page_b), 1, "live {next_is_live}: the closed tab's view is dropped");
    }
}

/// With no tab left the closed one's view is emptied on one turn, not on each.
#[test]
fn the_last_tabs_view_is_unloaded_once() {
    let (state, _dir) = crate::internal_nav_tests::state_with_tab("http://127.0.0.1/a");
    let a = state.lock().unwrap().shell.get_active_tab().unwrap().id;
    let views = std::cell::RefCell::new(TabViews::new(true, Some(a), make(Mode::ContentThread)));
    load(&views.borrow().active_content(), &page("A"));
    state.lock().unwrap().close_tab(a).unwrap();
    let shown = turn(&views, &state);
    assert_eq!(rk(&shown).take_chrome_updates().url.as_deref(), Some(""));
    assert_eq!(views.borrow().live_count(), 0);
    turn(&views, &state);
    assert_eq!(rk(&shown).take_chrome_updates().url, None, "unloaded again");
}

/// The shown tab went to another workspace and left none here, and no new view could be built: its own is emptied, so
/// it loads when it is shown.
#[test]
fn a_tab_whose_view_was_emptied_loads_again() {
    let (a, b) = (TabId(9133), TabId(9134));
    let mut views = two_tabs(Mode::ContentThread, a, b);
    assert!(views.clear_active(|_| true, || None).is_empty());
    assert_eq!(views.activate(a, || None), Activation::Shown { load: false }, "tab A was not touched");
    assert_eq!(read(&views.active_content(), "document.title"), "A");
    assert_eq!(views.activate(b, || None), Activation::Shown { load: true });
}

/// The shown view stays while its tab is the active one, even when the
/// shell no longer lists it (the next tab is shown first, then retained).
#[test]
fn the_shown_view_is_never_dropped() {
    let (a, b) = (TabId(9131), TabId(9132));
    let mut views = two_tabs(Mode::ContentThread, a, b);
    let shown = Arc::downgrade(&views.active_content());
    let dropped = views.retain(|_| false);
    assert_eq!(dropped, vec![a]);
    assert!(shown.upgrade().is_some());
}

/// Flag off (the default until VT7): one shared view, and every switch loads.
#[test]
fn with_the_flag_off_every_switch_loads_the_shared_view() {
    let (a, b) = (TabId(9141), TabId(9142));
    let first = make(Mode::ContentThread);
    let mut views = TabViews::new(false, Some(a), Arc::clone(&first));
    let mut built = 0;
    assert_eq!(views.activate(b, || { built += 1; None }), Activation::Shown { load: true });
    assert_eq!(views.activate(a, || { built += 1; None }), Activation::Shown { load: true });
    assert_eq!(views.activate(a, || { built += 1; None }), Activation::Unchanged);
    assert_eq!(built, 0, "no view is built with the flag off");
    assert!(Arc::ptr_eq(&views.active_content(), &first));
    assert!(views.take_fresh(b));
}

/// A local server for the cookie test: `/set` answers with a session cookie,
/// `/echo` answers with the `Cookie` header it got (or "none").
fn cookie_server() -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            if reader.read_line(&mut request_line).is_err() {
                continue;
            }
            let mut cookie = String::from("none");
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(value) = line.strip_prefix("Cookie: ").or_else(|| line.strip_prefix("cookie: ")) {
                    cookie = value.trim().to_string();
                }
            }
            let mut stream = stream;
            let (extra, body) = if request_line.starts_with("GET /set") {
                ("Set-Cookie: sid=tab-a-login; Path=/\r\n", "<title>set</title><p id=c>set</p>".to_string())
            } else {
                ("", format!("<title>echo</title><p id=c>{cookie}</p>"))
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn load_url(content: &UnifiedContentWebView, url: &str) {
    let view = rk(content);
    view.wry_load_url(url).expect("load");
    let deadline = Instant::now() + EVENT_LIMIT;
    while view.step_load() {
        assert!(Instant::now() < deadline, "the page did not load");
    }
}

/// `expr` once it reads `want` (a content-thread page answers between its
/// own turns, so the first read can come before the load ends).
fn read_until(content: &UnifiedContentWebView, expr: &str, want: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + EVENT_LIMIT;
    loop {
        let value = read(content, expr);
        if want(&value) || Instant::now() >= deadline {
            return value;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Section 3 step 4: a tab hidden mid-gesture does not keep it. The press
/// is cancelled (`pointercancel`), a held key hears its `keyup`, an open
/// composition is committed, and the window hears `blur` with
/// `document.hasFocus()` false. Shown again, it hears `focus`.
#[test]
fn switch_releases_held_input() {
    const HELD: &str = "<title>A</title><body style='margin:0'><input id=f>\
         <div id=box style='width:400px;height:300px'></div><script>\
         window.log = [];\
         ['pointerdown', 'pointercancel', 'keydown', 'keyup', 'compositionend'].forEach(function (t) {\
           document.addEventListener(t, function (e) { log.push(t + (e.key ? ':' + e.key : '')); }, true);\
         });\
         window.addEventListener('blur', function () { log.push('blur:' + document.hasFocus()); });\
         window.addEventListener('focus', function () { log.push('focus:' + document.hasFocus()); });\
         </script></body>";
    for mode in MODES {
        let (a, b) = (TabId(9161), TabId(9162));
        let mut views = TabViews::new(true, Some(a), make(mode));
        load(&views.active_content(), HELD);
        views.mark_loaded(a);
        let page_a = views.active_content();
        let view_a = rk(&page_a);
        assert_eq!(read(&page_a, "log.length"), "0", "{mode:?}: the page is there");
        view_a.handle_text_key(0x4A, "j", false, false, false);
        view_a.mouse_down_at_point(100.0, 100.0);
        assert_eq!(read_until(&page_a, "log.join(' ')", |l| l.contains("pointerdown")), "keydown:j pointerdown", "{mode:?}");

        assert_eq!(select(&mut views, b, mode, &page("B")), Activation::Shown { load: true }, "{mode:?}");
        let log = read_until(&page_a, "log.join(' ')", |l| l.contains("blur"));
        assert_eq!(log, "keydown:j pointerdown pointercancel keyup:j blur:false", "{mode:?}: hidden tab A");
        assert_eq!(read(&page_a, "document.hasFocus()"), "false", "{mode:?}");
        // The shown tab has the focus.
        assert_eq!(read(&views.active_content(), "document.hasFocus()"), "true", "{mode:?}");

        assert_eq!(views.activate(a, || None), Activation::Shown { load: false }, "{mode:?}");
        let log = read_until(&page_a, "log.join(' ')", |l| l.contains("focus:"));
        assert!(log.ends_with("blur:false focus:true"), "{mode:?}: tab A shown again heard {log:?}");

        // An open composition is committed as it stands.
        page_a_compose(&page_a);
        assert_eq!(views.activate(b, || None), Activation::Shown { load: false }, "{mode:?}");
        let log = read_until(&page_a, "log.join(' ')", |l| l.matches("blur").count() == 2);
        assert!(log.contains("compositionend"), "{mode:?}: {log:?}");
        assert_eq!(read(&page_a, "document.getElementById('f').value"), "ka", "{mode:?}");
        // Released once: nothing was held the second time.
        assert_eq!(log.matches("keyup").count() + log.matches("pointercancel").count(), 2, "{mode:?}: {log:?}");
    }
}

/// A dead key the window hands over (`dispatch_view_input`) reaches the page by name, with and without a content thread.
#[test]
fn a_dead_key_reaches_the_page() {
    const PAGE: &str = "<title>A</title><body><script>window.log = [];\
         ['keydown', 'keypress', 'keyup'].forEach(function (t) {\
           document.addEventListener(t, function (e) { log.push([t, e.key, e.code, e.altKey].join(':')); }, true);\
         });</script></body>";
    for mode in MODES {
        let mut views = TabViews::new(true, Some(TabId(9171)), make(mode));
        load(&views.active_content(), PAGE);
        views.mark_loaded(TabId(9171));
        let content = views.active_content();
        assert_eq!(read(&content, "log.length"), "0", "{mode:?}: the page is there");
        for up in [false, true] {
            rk(&content).handle_dead_key("KeyE", up, (false, false, true));
        }
        let log = read_until(&content, "log.join(' ')", |l| l.contains("keyup"));
        assert_eq!(log, "keydown:Dead:KeyE:true keyup:Dead:KeyE:true", "{mode:?}");
    }
}

/// VT2 (section 5): a tab hidden behind another reads `document.hidden` and hears
/// `visibilitychange`, once per change; shown again, the same back. A document loaded while its
/// tab is hidden starts hidden, with no event.
#[test]
fn visibilitychange_fires() {
    const VIS: &str = "<title>A</title><script>window.log = [];\
         document.addEventListener('visibilitychange', function (e) {\
           log.push(document.visibilityState + ':' + document.hidden + ':' + e.isTrusted);\
         });</script>";
    for mode in MODES {
        let (a, b) = (TabId(9181), TabId(9182));
        let mut views = TabViews::new(true, Some(a), make(mode));
        load(&views.active_content(), VIS);
        views.mark_loaded(a);
        let page_a = views.active_content();
        assert_eq!(read(&page_a, "document.visibilityState"), "visible", "{mode:?}");

        assert_eq!(select(&mut views, b, mode, &page("B")), Activation::Shown { load: true }, "{mode:?}");
        let log = read_until(&page_a, "log.join(' ')", |l| !l.is_empty());
        assert_eq!(log, "hidden:true:true", "{mode:?}: hidden tab A");
        assert_eq!(read(&views.active_content(), "document.hidden"), "false", "{mode:?}: the shown tab");

        assert_eq!(views.activate(a, || None), Activation::Shown { load: false }, "{mode:?}");
        let log = read_until(&page_a, "log.join(' ')", |l| l.contains("visible"));
        assert_eq!(log, "hidden:true:true visible:false:true", "{mode:?}: shown again");

        // A load in the hidden tab: the new document is hidden from its first script.
        assert_eq!(views.activate(b, || None), Activation::Shown { load: false }, "{mode:?}");
        load(&page_a, "<title>A2</title><script>window.first = document.visibilityState; window.log = [];\
                       document.addEventListener('visibilitychange', function () { log.push('x'); });</script>");
        assert_eq!(read(&page_a, "window.first"), "hidden", "{mode:?}");
        assert_eq!(read(&page_a, "log.length"), "0", "{mode:?}: no event for the new document");
    }
}

/// VT2: the events of a hide and a show come in Chrome 148's order
/// (`docs/diagnostics/2026-12-21/hidden_tab_cft148.json`): hidden, the window's `blur` then
/// `visibilitychange`; shown, `visibilitychange` then the window's `focus`.
#[test]
fn hide_and_show_events_come_in_chromes_order() {
    const ORDER: &str = "<title>A</title><script>window.log = [];\
         document.addEventListener('visibilitychange', function () { log.push('vis:' + document.visibilityState); });\
         ['focus', 'blur'].forEach(function (t) {\
           addEventListener(t, function (e) { if (e.target === window) log.push(t); });\
         });</script>";
    for mode in MODES {
        let (a, b) = (TabId(9185), TabId(9186));
        let mut views = TabViews::new(true, Some(a), make(mode));
        load(&views.active_content(), ORDER);
        views.mark_loaded(a);
        let page_a = views.active_content();
        assert_eq!(select(&mut views, b, mode, &page("B")), Activation::Shown { load: true }, "{mode:?}");
        let log = read_until(&page_a, "log.join(' ')", |l| l.contains("vis:hidden"));
        assert_eq!(log, "blur vis:hidden", "{mode:?}: hidden");
        assert_eq!(views.activate(a, || None), Activation::Shown { load: false }, "{mode:?}");
        let log = read_until(&page_a, "log.join(' ')", |l| l.contains("focus"));
        assert_eq!(log, "blur vis:hidden vis:visible focus", "{mode:?}: shown");
    }
}

/// A page that counts its timers and animation frames, and changes its text on each interval.
const COUNTS: &str = "<title>A</title><p id=t>0</p><script>\
     window.ticks = 0; window.links = 0; window.frames = 0;\
     setInterval(function () { ticks++; document.getElementById('t').textContent = ticks; }, 10);\
     (function chain() { links++; setTimeout(chain, 0); })();\
     (function frame() { frames++; requestAnimationFrame(frame); })();\
     </script>";

fn count(content: &UnifiedContentWebView, name: &str) -> u64 {
    read(content, name).parse().unwrap_or(0)
}

/// VT2 (section 5): a hidden tab's timers wake about once a second (Chrome 148 on a real window:
/// 1-3 runs a second, `docs/diagnostics/2026-12-21/hidden_tab_cft148.json`): a 10 ms interval and a `setTimeout(0)` chain each run at
/// most once per wake while hidden, and at full rate again once shown. Content thread only: inline
/// background pages get their turns from the window loop (section 5, inline mode).
#[test]
fn background_timers_throttled() {
    let (a, b) = (TabId(9191), TabId(9192));
    let mut views = TabViews::new(true, Some(a), make(Mode::ContentThread));
    load(&views.active_content(), COUNTS);
    views.mark_loaded(a);
    let page_a = views.active_content();
    read_until(&page_a, "ticks", |t| t.parse::<u64>().unwrap_or(0) > 20);
    assert_eq!(select(&mut views, b, Mode::ContentThread, &page("B")), Activation::Shown { load: true });
    // Let the hide land, then measure 3 s hidden.
    std::thread::sleep(Duration::from_millis(300));
    let (ticks, links) = (count(&page_a, "ticks"), count(&page_a, "links"));
    std::thread::sleep(Duration::from_millis(3000));
    let (ticks2, links2) = (count(&page_a, "ticks"), count(&page_a, "links"));
    assert!(ticks2 - ticks <= 5, "a 10 ms interval ran {} times in 3 s hidden", ticks2 - ticks);
    assert!(links2 - links <= 5, "a setTimeout(0) chain ran {} links in 3 s hidden", links2 - links);

    assert_eq!(views.activate(a, || None), Activation::Shown { load: false });
    std::thread::sleep(Duration::from_millis(300));
    let ticks3 = count(&page_a, "ticks");
    std::thread::sleep(Duration::from_millis(1000));
    let shown = count(&page_a, "ticks") - ticks3;
    assert!(shown >= 30, "shown again, the 10 ms interval ran only {shown} times in 1 s");
}

/// VT2 (section 5): a hidden tab runs no animation frame callbacks and publishes no frame, though
/// its timers still change the page; shown again, the held callbacks run and a frame comes.
#[test]
fn background_no_raf_no_paint() {
    let (a, b) = (TabId(9193), TabId(9194));
    let mut views = TabViews::new(true, Some(a), make(Mode::ContentThread));
    load(&views.active_content(), COUNTS);
    views.mark_loaded(a);
    let page_a = views.active_content();
    read_until(&page_a, "frames", |f| f.parse::<u64>().unwrap_or(0) > 5);
    assert_eq!(select(&mut views, b, Mode::ContentThread, &page("B")), Activation::Shown { load: true });
    std::thread::sleep(Duration::from_millis(300));
    let frames = count(&page_a, "frames");
    let published = rk(&page_a).published_frame_for_test();
    let ticks = count(&page_a, "ticks");
    std::thread::sleep(Duration::from_millis(2500));
    assert!(count(&page_a, "ticks") > ticks, "the hidden page's timers still run");
    assert_eq!(count(&page_a, "frames"), frames, "no animation frame ran while hidden");
    assert_eq!(rk(&page_a).published_frame_for_test(), published, "no frame was published while hidden");

    assert_eq!(views.activate(a, || None), Activation::Shown { load: false });
    let after = read_until(&page_a, "frames", |f| f.parse::<u64>().unwrap_or(0) > frames);
    assert!(after.parse::<u64>().unwrap_or(0) > frames, "shown again, the held frame callbacks ran");
    let deadline = Instant::now() + Duration::from_secs(5);
    while rk(&page_a).published_frame_for_test() == published && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_ne!(rk(&page_a).published_frame_for_test(), published, "shown again, a frame was published");
}

/// VT2 (R2 on #2128): a message is a task, not a timer. A hidden tab's `MessageChannel` and
/// `postMessage` chains keep running (React's scheduler drives its work through
/// `MessageChannel`); Chrome 148 in `docs/diagnostics/2026-12-21/hidden_tab_cft148.json`
/// ("mc", "pm").
#[test]
fn a_hidden_page_still_gets_its_messages() {
    const MESSAGES: &str = "<title>A</title><script>window.mc = 0; window.pm = 0;\
         var ch = new MessageChannel();\
         ch.port1.onmessage = function () { mc++; ch.port2.postMessage(0); };\
         ch.port2.postMessage(0);\
         addEventListener('message', function (e) { if (e.data === 'pm') { pm++; postMessage('pm', '*'); } });\
         postMessage('pm', '*');</script>";
    let (a, b) = (TabId(9195), TabId(9196));
    let mut views = TabViews::new(true, Some(a), make(Mode::ContentThread));
    load(&views.active_content(), MESSAGES);
    views.mark_loaded(a);
    let page_a = views.active_content();
    read_until(&page_a, "mc", |n| n.parse::<u64>().unwrap_or(0) > 10);
    assert_eq!(select(&mut views, b, Mode::ContentThread, &page("B")), Activation::Shown { load: true });
    read_until(&page_a, "document.hidden", |h| h == "true");
    std::thread::sleep(Duration::from_millis(300));
    let (mc, pm) = (count(&page_a, "mc"), count(&page_a, "pm"));
    std::thread::sleep(Duration::from_millis(1000));
    let (mc2, pm2) = (count(&page_a, "mc") - mc, count(&page_a, "pm") - pm);
    assert!(mc2 >= 100, "hidden, a MessageChannel chain ran only {mc2} links in 1 s");
    assert!(pm2 >= 100, "hidden, a postMessage chain ran only {pm2} links in 1 s");
}

/// VT2 (R2 on #2128): a hidden page's wake that runs out of time in one turn goes on in the
/// next ones; its timers are not left for a later wake, a second apart each.
#[test]
fn a_busy_wake_finishes_its_timers() {
    const BUSY: &str = "<title>A</title><script>window.done = 0;\
         document.addEventListener('visibilitychange', function () {\
           if (!document.hidden) return;\
           for (var i = 0; i < 30; i++) setTimeout(function () {\
             var end = performance.now() + 20; while (performance.now() < end) {} done++;\
           }, 0);\
         });</script>";
    let (a, b) = (TabId(9197), TabId(9198));
    let mut views = TabViews::new(true, Some(a), make(Mode::ContentThread));
    load(&views.active_content(), BUSY);
    views.mark_loaded(a);
    let page_a = views.active_content();
    assert_eq!(select(&mut views, b, Mode::ContentThread, &page("B")), Activation::Shown { load: true });
    let started = Instant::now();
    let deadline = started + Duration::from_millis(3000);
    while count(&page_a, "done") < 30 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let done = count(&page_a, "done");
    assert_eq!(done, 30, "a hidden page's wake ran {done} of 30 busy timers in 3 s");
}

/// VT2 (R2 on #2128): with view per tab off, a minimised window's page is hidden as in Chrome:
/// `document.hidden`, timers on 1 s wakes, no animation frame or paint. Restored, it paints at
/// once and its timers run at full rate again. Sound is not paused by hiding
/// (`a_hidden_page_playing_sound_keeps_its_timers`), and downloads are not the page's.
#[test]
fn with_the_flag_off_a_minimised_window_hides_its_page() {
    let content = make(Mode::ContentThread);
    let views = TabViews::new(false, Some(TabId(9199)), Arc::clone(&content));
    assert!(!views.per_tab());
    load(&content, COUNTS);
    read_until(&content, "frames", |f| f.parse::<u64>().unwrap_or(0) > 5);
    assert!(rk(&content).set_page_visible(false), "minimised");
    assert_eq!(read_until(&content, "document.hidden", |h| h == "true"), "true");
    std::thread::sleep(Duration::from_millis(300));
    let (ticks, frames) = (count(&content, "ticks"), count(&content, "frames"));
    let published = rk(&content).published_frame_for_test();
    std::thread::sleep(Duration::from_millis(2000));
    let hidden_ticks = count(&content, "ticks") - ticks;
    assert!(hidden_ticks <= 4, "minimised, a 10 ms interval ran {hidden_ticks} times in 2 s");
    assert_eq!(count(&content, "frames"), frames, "no animation frame while minimised");
    assert_eq!(rk(&content).published_frame_for_test(), published, "no frame published while minimised");

    assert!(rk(&content).set_page_visible(true), "restored");
    let deadline = Instant::now() + Duration::from_millis(500);
    while rk(&content).published_frame_for_test() == published && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_ne!(rk(&content).published_frame_for_test(), published, "restored, a frame within 500 ms");
    std::thread::sleep(Duration::from_millis(200));
    let ticks = count(&content, "ticks");
    std::thread::sleep(Duration::from_millis(1000));
    let shown = count(&content, "ticks") - ticks;
    assert!(shown >= 30, "restored, the 10 ms interval ran only {shown} times in 1 s");
}

/// VT2 (R2 on #2128): a page whose window was resized while it was hidden is shown at the new
/// size: the first frame after showing is laid out for it, not for the old one. Shown at once
/// after the resize (the engine's `a_resize_queued_just_before_showing_is_in_the_first_shown_frame`
/// pins the no-turn-between case).
#[test]
fn a_page_resized_while_hidden_shows_at_its_new_size() {
    let (a, b) = (TabId(9200), TabId(9201));
    let mut views = TabViews::new(true, Some(a), make(Mode::ContentThread));
    load(&views.active_content(), &page("A"));
    views.mark_loaded(a);
    let page_a = views.active_content();
    let deadline = Instant::now() + EVENT_LIMIT;
    while rk(&page_a).published_size_for_test() != Some((800, 600)) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(rk(&page_a).published_size_for_test(), Some((800, 600)));
    assert_eq!(select(&mut views, b, Mode::ContentThread, &page("B")), Activation::Shown { load: true });
    read_until(&page_a, "document.hidden", |h| h == "true");
    let published = rk(&page_a).published_frame_for_test();
    rk(&page_a).set_bounds_internal(Bounds::new(0, 0, 1000, 700)).expect("resize");

    assert_eq!(views.activate(a, || None), Activation::Shown { load: false });
    let deadline = Instant::now() + Duration::from_millis(500);
    while rk(&page_a).published_frame_for_test() == published && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_ne!(rk(&page_a).published_frame_for_test(), published, "shown, a frame within 500 ms");
    assert_eq!(rk(&page_a).published_size_for_test(), Some((1000, 700)), "the first shown frame is at the new size");
}

/// A field focused when its tab is hidden keeps the focus. It hears `blur`
/// and `focusout` before the window's `blur`, and when shown again `focus`
/// and `focusin` after the window's `focus` (Blink,
/// `DispatchEventsOnWindowAndFocusedElement`). A click in it after the
/// switch then hears no second `focus` (real-window m1d).
#[test]
fn a_focused_field_keeps_the_focus_across_a_switch() {
    const FIELD: &str = "<title>A</title><body style='margin:0'><input id=f><script>\
         window.log = [];\
         var f = document.getElementById('f');\
         ['focus', 'blur', 'focusin', 'focusout'].forEach(function (t) {\
           f.addEventListener(t, function () { log.push(t + ':f'); });\
           window.addEventListener(t, function (e) { if (e.target === window) log.push(t + ':window'); });\
         });\
         f.focus(); log.length = 0;\
         </script></body>";
    for mode in MODES {
        let (a, b) = (TabId(9171), TabId(9172));
        let mut views = TabViews::new(true, Some(a), make(mode));
        load(&views.active_content(), FIELD);
        views.mark_loaded(a);
        let page_a = views.active_content();
        assert_eq!(read(&page_a, "document.activeElement.id"), "f", "{mode:?}");

        assert_eq!(select(&mut views, b, mode, &page("B")), Activation::Shown { load: true }, "{mode:?}");
        let log = read_until(&page_a, "log.join(' ')", |l| l.contains("blur:window"));
        assert_eq!(log, "blur:f focusout:f blur:window", "{mode:?}: hidden tab A");
        assert_eq!(read(&page_a, "document.activeElement.id"), "f", "{mode:?}: the field keeps the focus");

        assert_eq!(views.activate(a, || None), Activation::Shown { load: false }, "{mode:?}");
        let log = read_until(&page_a, "log.join(' ')", |l| l.contains("focusin:f"));
        assert_eq!(log, "blur:f focusout:f blur:window focus:window focus:f focusin:f", "{mode:?}: shown again");
        assert_eq!(read(&page_a, "document.activeElement.id"), "f", "{mode:?}");
    }
}

fn page_a_compose(page_a: &UnifiedContentWebView) {
    let view = rk(page_a);
    view.read_for_test("document.getElementById('f').focus()");
    view.ime_input(rustkit_viewhost::ImeInput::SetMarked("ka".into()));
    assert_eq!(read_until(page_a, "document.getElementById('f').value", |v| v == "ka"), "ka");
}

fn words(name: &str, text: &str) -> String {
    format!("<title>{name}</title><body><p>{text}</p></body>")
}

/// Poll until `tab`'s search has been answered.
fn answered(views: &mut TabViews, tab: TabId) {
    let deadline = Instant::now() + EVENT_LIMIT;
    while !views.poll_finds().contains(&tab) {
        assert!(Instant::now() < deadline, "the find was not answered");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn found(query: &str, count: i64, index: i64) -> Option<FindState> {
    Some(FindState { query: query.into(), case_sensitive: false, count, index })
}

const MARKS: &str = "document.querySelectorAll('.zen-find-match').length";

/// Section 4.4: each tab keeps its own find bar. A search runs in the shown
/// tab only; switching shows the shown tab's bar (closed for a tab that
/// never searched) and back again finds "2 of 3" where it was.
#[test]
fn find_state_follows_tab() {
    for mode in MODES {
        let (a, b) = (TabId(9171), TabId(9172));
        let mut views = TabViews::new(true, Some(a), make(mode));
        load(&views.active_content(), &words("A", "apple pear apple plum apple"));
        views.mark_loaded(a);
        let page_a = views.active_content();
        views.find("apple", false, "reset");
        answered(&mut views, a);
        views.find("apple", false, "next");
        answered(&mut views, a);
        assert_eq!(views.find_state(a).cloned(), found("apple", 3, 1), "{mode:?}");

        assert_eq!(select(&mut views, b, mode, &words("B", "apple tart")), Activation::Shown { load: true }, "{mode:?}");
        let page_b = views.active_content();
        assert_eq!(views.find_state(b), None, "{mode:?}: B never searched");
        assert_eq!(read(&page_b, MARKS), "0", "{mode:?}");

        views.find("apple", false, "reset");
        answered(&mut views, b);
        assert_eq!(views.find_state(b).cloned(), found("apple", 1, 0), "{mode:?}");
        assert_eq!(views.find_state(a).cloned(), found("apple", 3, 1), "{mode:?}: A untouched");
        assert_eq!(read(&page_a, MARKS), "3", "{mode:?}");

        assert_eq!(views.activate(a, || None), Activation::Shown { load: false }, "{mode:?}");
        assert_eq!(views.find_state(a).cloned(), found("apple", 3, 1), "{mode:?}: A's bar as it was");
        // Closing A's bar leaves B's.
        views.find("", false, "reset");
        answered(&mut views, a);
        assert_eq!(views.find_state(a), None, "{mode:?}");
        assert_eq!(read(&page_a, MARKS), "0", "{mode:?}");
        assert_eq!(views.find_state(b).cloned(), found("apple", 1, 0), "{mode:?}");
        // A closed tab's bar goes with it.
        assert_eq!(views.retain(|tab| tab != b), vec![b], "{mode:?}");
        assert_eq!(views.find_state(b), None, "{mode:?}");
    }
}

/// Section 4.3: the mute button on a tab mutes that tab's page, shown or
/// not, and no other.
#[test]
fn mute_goes_to_its_own_tab() {
    let media = |name: &str| format!("<title>{name}</title><body><audio id=s></audio><video id=v></video></body>");
    const MUTED: &str = "[document.getElementById('s').muted, document.getElementById('v').muted].join(',')";
    for mode in MODES {
        let (a, b) = (TabId(9181), TabId(9182));
        let mut views = TabViews::new(true, Some(a), make(mode));
        load(&views.active_content(), &media("A"));
        views.mark_loaded(a);
        let page_a = views.active_content();
        assert_eq!(select(&mut views, b, mode, &media("B")), Activation::Shown { load: true }, "{mode:?}");
        let page_b = views.active_content();

        // A is hidden: its own page is muted, the shown one is not.
        assert!(views.set_muted(a, true), "{mode:?}");
        assert_eq!(read_until(&page_a, MUTED, |m| m == "true,true"), "true,true", "{mode:?}");
        assert_eq!(read(&page_b, MUTED), "false,false", "{mode:?}");
        assert!(views.set_muted(a, false), "{mode:?}");
        assert_eq!(read_until(&page_a, MUTED, |m| m == "false,false"), "false,false", "{mode:?}");
        // A tab with no page has nothing to tell.
        assert!(!views.set_muted(TabId(9189), true), "{mode:?}");
    }
}

/// A local server whose page arrives after `delay`, so a load is still in
/// progress when the test acts.
fn slow_server(delay: Duration) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            std::thread::sleep(delay);
            let body = "<title>slow</title><p>slow</p>";
            let mut stream = stream;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// R2 note 1 on #1842: an inline page (`HIWAVE_CONTENT_THREAD=0`) whose load
/// holds its endpoint must still hear that its tab was hidden; dropping the
/// command left it focused and shown until a later switch.
#[test]
fn a_tab_hidden_mid_load_hears_it() {
    let base = slow_server(Duration::from_millis(400));
    let content = make(Mode::Inline);
    load(&content, &page("A"));
    let view = rk(&content);
    view.wry_load_url(&format!("{base}/slow")).expect("load");
    assert!(view.step_load(), "the load is still in progress");
    view.set_tab_shown(false);
    let deadline = Instant::now() + EVENT_LIMIT;
    while view.step_load() {
        assert!(Instant::now() < deadline, "the page did not load");
    }
    assert_eq!(read(&content, "document.title"), "slow");
    assert_eq!(read(&content, "document.hasFocus()"), "false", "the hidden tab is not focused");
}

/// R2 on #1828: the app's jar is process-wide, so tests would share it
/// across parallel tests (cookies ignore the port: every local test server
/// is `127.0.0.1`). Views a test makes on their own keep their own jar; a
/// test that wants one jar passes it.
#[test]
fn each_test_view_has_its_own_jar() {
    for mode in MODES {
        let base = cookie_server();
        let a = make(mode);
        load_url(&a, &format!("{base}/set"));
        assert_eq!(read_until(&a, "document.title", |t| t == "set"), "set", "{mode:?}");
        let b = make(mode);
        load_url(&b, &format!("{base}/echo"));
        let sent = read_until(&b, "document.getElementById('c') && document.getElementById('c').textContent", |t| !t.is_empty());
        assert_eq!(sent, "none", "{mode:?}: a separate test view sent {sent:?}");
    }
}

/// R2 on #1828: one engine per tab must not mean one cookie jar per tab. A
/// login cookie set in tab A is sent by tab B, and by a tab opened after A's
/// view is gone (closed or discarded), as with develop's one shared view.
#[test]
fn cookies_are_shared_across_tab_views() {
    for mode in MODES {
        let base = cookie_server();
        let jar = Arc::new(rustkit_net::CookieJar::new());
        let (a, b, c) = (TabId(9151), TabId(9152), TabId(9153));
        let mut views = TabViews::new(true, Some(a), make_in(mode, &jar));
        load_url(&views.active_content(), &format!("{base}/set"));
        let page_a = views.active_content();
        assert_eq!(read_until(&page_a, "document.title", |t| t == "set"), "set", "{mode:?}");

        assert_eq!(views.activate(b, || Some(make_in(mode, &jar))), Activation::Shown { load: true }, "{mode:?}");
        load_url(&views.active_content(), &format!("{base}/echo"));
        views.mark_loaded(b);
        let sent = read_until(&views.active_content(), "document.getElementById('c') && document.getElementById('c').textContent", |t| t.contains("sid="));
        assert!(sent.contains("sid=tab-a-login"), "{mode:?}: tab B sent {sent:?}, not tab A's cookie");

        // Tab A goes (closed or discarded); a later tab still has the cookie.
        assert_eq!(views.retain(|tab| tab != a), vec![a], "{mode:?}");
        drop(page_a);
        assert_eq!(views.activate(c, || Some(make_in(mode, &jar))), Activation::Shown { load: true }, "{mode:?}");
        load_url(&views.active_content(), &format!("{base}/echo"));
        let sent = read_until(&views.active_content(), "document.getElementById('c') && document.getElementById('c').textContent", |t| t.contains("sid="));
        assert!(sent.contains("sid=tab-a-login"), "{mode:?}: tab C sent {sent:?} after tab A's view was dropped");
    }
}

/// A server for a POST form aimed at a new tab: `/p` is the form, and any other path answers
/// with the request's method, path and body in `#landed`.
fn post_server() -> String {
    post_server_counted().0
}

/// [`post_server`], and how many POSTs it has answered.
fn post_server_counted() -> (String, Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let posts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = Arc::clone(&posts);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            let end = loop {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break None,
                    Ok(n) => request.extend_from_slice(&buf[..n]),
                }
                if let Some(i) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    break Some(i + 4);
                }
            };
            let Some(end) = end else { continue };
            let head = String::from_utf8_lossy(&request[..end]).to_string();
            let length: usize = head
                .lines()
                .find_map(|l| l.split_once(':').filter(|(n, _)| n.eq_ignore_ascii_case("content-length")))
                .and_then(|(_, v)| v.trim().parse().ok())
                .unwrap_or(0);
            while request.len() < end + length {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => request.extend_from_slice(&buf[..n]),
                }
            }
            let mut first = head.lines().next().unwrap_or("").split(' ');
            let (method, path) = (first.next().unwrap_or(""), first.next().unwrap_or("/"));
            if method == "POST" {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            let body = if path == "/p" {
                "<!doctype html><title>form</title><body style='margin:0'>\
                 <form method=post action='/s' target=_blank><input type=hidden name=q value=x>\
                 <button id=b style='display:block;margin:0;width:200px;height:40px'>go</button></form></body>"
                    .to_string()
            } else {
                let sent = String::from_utf8_lossy(&request[end..]);
                format!("<!doctype html><title>landed</title><pre id=landed>{method} {path} {sent}</pre>")
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (format!("http://127.0.0.1:{port}"), posts)
}

const LANDED: &str = "document.getElementById('landed') ? document.getElementById('landed').textContent : 'none'";

/// Load the POST form page (`post_server`'s `/p`) in `form`, click its button as a person does,
/// and take the one tab the page asks for, with its POST.
fn click_post_form(form: &Arc<UnifiedContentWebView>, base: &str, case: &str) -> rustkit_engine::OpenRequest {
    load_url(form, &format!("{base}/p"));
    assert_eq!(read_until(form, "document.title", |t| t == "form"), "form", "{case}");
    let rect = read(
        form,
        "(function(){var r = document.getElementById('b').getBoundingClientRect(); \
         return (r.left + r.width / 2) + ',' + (r.top + r.height / 2);})()",
    );
    let (x, y) = rect.split_once(',').expect("a rect");
    let (x, y): (f32, f32) = (x.parse().unwrap(), y.parse().unwrap());
    rk(form).mouse_down_at_point(x, y);
    rk(form).click_at_point(x, y);
    let deadline = Instant::now() + EVENT_LIMIT;
    let mut opened = loop {
        let opened = rk(form).take_open_requests();
        if !opened.is_empty() || Instant::now() >= deadline {
            break opened;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(opened.len(), 1, "{case}: one tab: {opened:?}");
    let open = opened.remove(0);
    assert!(open.post.is_some(), "{case}: the request carries the POST");
    open
}

/// WINDOW-OPEN x VIEW-PER-TAB (R2 on #1850): a person's click on a `method=post
/// target=_blank` form opens a tab, and the view that loads that tab sends the POST with its
/// body. Flag off that is the one shared view the form was on; flag on it is the new tab's own
/// view, and the form's view forgets the POST (its own later load of that URL is a GET). This
/// makes the event loop's calls: `note_open_request` for each tab the page asked for, then
/// `arm_open_post_for` before the shown view loads it (`on_navigate`).
#[test]
fn a_post_form_aimed_at_a_new_tab_posts_from_the_view_that_loads_it() {
    for mode in MODES {
        for per_tab in [false, true] {
            let case = format!("{mode:?} per_tab={per_tab}");
            let base = post_server();
            let (a, b) = (TabId(9161), TabId(9162));
            let mut views = TabViews::new(per_tab, Some(a), make(mode));
            let form = views.active_content();
            views.mark_loaded(a);
            let opened = click_post_form(&form, &base, &case);
            let open = &opened;
            views.note_open_request(rk(&form), open, Some(b));

            // The event loop: the new tab is selected, then the shown view loads its URL.
            assert_eq!(views.activate(b, || Some(make(mode))), Activation::Shown { load: true }, "{case}");
            let shown = views.active_content();
            assert_eq!(Arc::ptr_eq(&shown, &form), !per_tab, "{case}: which view shows the tab");
            views.arm_open_post_for(Some(b), &open.url);
            load_url(&shown, &open.url);
            views.mark_loaded(b);
            let got = read_until(&shown, LANDED, |t| t != "none");
            assert_eq!(got, "POST /s q=x", "{case}: what the new tab's server saw");

            if per_tab {
                // The form's own view no longer has the POST armed.
                load_url(&form, &open.url);
                let got = read_until(&form, LANDED, |t| t != "none");
                assert_eq!(got, "GET /s ", "{case}: the form's view sent a stale POST");
            }
        }
    }
}

/// #1850 R2 6293641798: a form's POST to a new tab belongs to the tab made for it. When no tab
/// is made (a `hiwave:` or `file:` action, which `open_page_tab` refuses, or the tab's creation
/// failed), it is dropped: the form's view no longer has it armed, and nothing waits for a view.
/// And a waiting POST goes only to its own tab's first load: another tab loading that URL first
/// sends a GET. Either way a later load of the URL is never a silent resubmission.
#[test]
fn a_post_whose_tab_was_not_made_or_is_another_is_never_resent() {
    for mode in MODES {
        for per_tab in [false, true] {
            let case = format!("{mode:?} per_tab={per_tab}");
            let base = post_server();
            let (a, b, c) = (TabId(9171), TabId(9172), TabId(9173));

            // No tab made: the open request's outcome is None.
            let mut views = TabViews::new(per_tab, Some(a), make(mode));
            let form = views.active_content();
            views.mark_loaded(a);
            let open = click_post_form(&form, &base, &case);
            views.note_open_request(rk(&form), &open, None);
            assert_eq!(views.parked_posts(), 0, "{case}: a POST with no tab is not kept");
            // A later load of the URL, in the form's view or (flag on) another tab's.
            assert_eq!(views.activate(c, || Some(make(mode))), Activation::Shown { load: true }, "{case}");
            let later = views.active_content();
            views.arm_open_post_for(Some(c), &open.url);
            load_url(&later, &open.url);
            let got = read_until(&later, LANDED, |t| t != "none");
            assert_eq!(got, "GET /s ", "{case}: a later load after a failed open resent the POST");

            if per_tab {
                // A tab made (b), but another (c) loads the URL first: a GET. Then b's own load
                // still sends its POST.
                let mut views = TabViews::new(per_tab, Some(a), make(mode));
                let form = views.active_content();
                views.mark_loaded(a);
                let open = click_post_form(&form, &base, &case);
                views.note_open_request(rk(&form), &open, Some(b));
                assert_eq!(views.activate(c, || Some(make(mode))), Activation::Shown { load: true }, "{case}");
                let other = views.active_content();
                views.arm_open_post_for(Some(c), &open.url);
                load_url(&other, &open.url);
                let got = read_until(&other, LANDED, |t| t != "none");
                assert_eq!(got, "GET /s ", "{case}: another tab's load took b's POST");
                assert_eq!(views.activate(b, || Some(make(mode))), Activation::Shown { load: true }, "{case}");
                let own = views.active_content();
                views.arm_open_post_for(Some(b), &open.url);
                load_url(&own, &open.url);
                let got = read_until(&own, LANDED, |t| t != "none");
                assert_eq!(got, "POST /s q=x", "{case}: the tab made for the POST");
                assert_eq!(views.parked_posts(), 0, "{case}");
            }
        }
    }
}

/// The chrome as the event loop's handlers see it: what it is told is not this test's subject.
#[derive(Default)]
struct QuietChrome;

impl crate::ChromeUi for QuietChrome {
    fn eval(&self, _js: &str) -> Result<(), String> {
        Ok(())
    }
    fn place(&self, _rect: crate::Rect) {}
}

/// #2170 R2: a form's POST to a new tab, through the event loop's own handlers in the order the
/// app runs them (`reconcile_tab_views` each turn, `on_open_request`, `on_navigate_tab`,
/// `on_navigate`, `on_show_selected_tab`, the chrome's tab IPC), flag off (the default) and on.
/// The server counts POSTs: exactly one in the plain case and when the user switches away before
/// the new tab loads and back later, from the new tab only; none when the new tab closes first or
/// first goes elsewhere. Red at ed10243e3 with the flag off: the POST went out as a GET, and was
/// sent on a later switch back.
#[test]
fn a_post_for_a_new_tab_is_sent_once_through_the_app_path() {
    use crate::ipc::{self, IpcMessage};
    use crate::NavInitiator;
    let ord = std::sync::atomic::Ordering::SeqCst;
    for mode in MODES {
        for per_tab in [false, true] {
            for case in ["plain", "switch", "close", "elsewhere"] {
                let what = format!("{mode:?} per_tab={per_tab} {case}");
                let (base, posts) = post_server_counted();
                let (state, _dir) = crate::internal_nav_tests::state_with_tab(&format!("{base}/p"));
                let a = state.lock().unwrap().shell.get_active_tab().map(|t| t.id).expect("tab a");
                let content = make(mode);
                let views = std::cell::RefCell::new(TabViews::new(per_tab, Some(a), Arc::clone(&content)));
                let chrome = QuietChrome;
                let turn = || crate::reconcile_tab_views(&views, &state, || Some(make(mode)), &chrome);
                let settle = |shown: &UnifiedContentWebView| {
                    let deadline = Instant::now() + EVENT_LIMIT;
                    while rk(shown).step_load() {
                        assert!(Instant::now() < deadline, "{what}: the page did not load");
                    }
                };
                let activate = |tab: TabId| {
                    let r = ipc::commands::handle_message(&state, IpcMessage::ActivateTab { id: tab.0.to_string() });
                    assert!(matches!(r, ipc::IpcResponse::Success { .. }), "{what}");
                    let shown = turn();
                    crate::on_show_selected_tab(&views, &state, &shown, &chrome, tab.0);
                    settle(&shown);
                    shown
                };

                // Tab a shows the form; a person clicks it; the page asks for a tab.
                let shown = turn();
                crate::on_navigate(&views, format!("{base}/p"), NavInitiator::Browser, &state, &*shown, &chrome);
                settle(&shown);
                let open = click_post_form(&shown, &base, &what);
                let b = crate::on_open_request(&views, &state, rk(&shown), &open).expect("tab b made");
                let form_url = open.url.clone();

                match case {
                    "plain" => {
                        let shown = turn();
                        crate::on_navigate_tab(&views, b.0, form_url, NavInitiator::Page, &state, &*shown, &chrome);
                        settle(&shown);
                        assert_eq!(read_until(&shown, LANDED, |t| t != "none"), "POST /s q=x", "{what}");
                    }
                    "switch" => {
                        // The user picks tab a before the new tab's navigation is handled.
                        activate(a);
                        let shown = turn();
                        assert_eq!(
                            crate::on_navigate_tab(&views, b.0, form_url, NavInitiator::Page, &state, &*shown, &chrome),
                            None,
                            "{what}: tab b is not shown"
                        );
                        assert_eq!(posts.load(ord), 0, "{what}: sent from tab a");
                        let shown = activate(b);
                        assert_eq!(read_until(&shown, LANDED, |t| t != "none"), "POST /s q=x", "{what}: tab b, shown later");
                        activate(a);
                        activate(b);
                    }
                    "close" => {
                        activate(a);
                        let r = ipc::commands::handle_message(&state, IpcMessage::CloseTab { id: b.0.to_string() });
                        assert!(matches!(r, ipc::IpcResponse::Success { .. }), "{what}");
                        turn();
                        assert_eq!(views.borrow().parked_posts(), 0, "{what}: a closed tab's POST was kept");
                    }
                    "elsewhere" => {
                        // Tab b goes to another address before its own navigation is handled.
                        let shown = turn();
                        crate::on_navigate(&views, format!("{base}/other"), NavInitiator::Browser, &state, &*shown, &chrome);
                        settle(&shown);
                        assert_eq!(views.borrow().parked_posts(), 0, "{what}: kept after going elsewhere");
                        let shown = turn();
                        crate::on_navigate_tab(&views, b.0, form_url, NavInitiator::Page, &state, &*shown, &chrome);
                        settle(&shown);
                    }
                    _ => unreachable!(),
                }
                let want = if matches!(case, "plain" | "switch") { 1 } else { 0 };
                assert_eq!(posts.load(ord), want, "{what}: POSTs the server saw");
                assert_eq!(views.borrow().parked_posts(), 0, "{what}: nothing left waiting");
            }
        }
    }
}

/// A server that is two sites, `127.0.0.1` and `localhost`: `/set` sets a Strict and a Lax cookie, `/open` has a
/// link to a new tab at the first site's `/echo`, and `/echo`'s requests are listed by the cookies they carry.
fn two_site_server() -> (u16, Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let list = Arc::clone(&seen);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => request.extend_from_slice(&buf[..n]),
                }
            }
            let head = String::from_utf8_lossy(&request).to_string();
            let path = head.split(' ').nth(1).unwrap_or("/").to_string();
            let cookies = head
                .lines()
                .find_map(|l| l.split_once(": ").filter(|(n, _)| n.eq_ignore_ascii_case("cookie")))
                .map(|(_, v)| v.trim().to_string())
                .unwrap_or_default();
            if path == "/echo" {
                list.lock().unwrap().push(cookies);
            }
            let set = if path == "/set" {
                "Set-Cookie: strict=1; SameSite=Strict; Path=/\r\nSet-Cookie: lax=1; SameSite=Lax; Path=/\r\n"
            } else {
                ""
            };
            let body = format!(
                "<!doctype html><title>{path}</title><body style='margin:0'>\
                 <a id=b href='http://127.0.0.1:{port}/echo' target=_blank style='display:block;width:200px;height:40px'>go</a>"
            );
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n{set}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (port, seen)
}

/// A tab another site's page opened stays that page's on every way back to it: a workspace away and back, a copy
/// of the tab, its first load by selecting it, the Back button, and a menu's link in a new tab. A typed address is
/// the user's.
#[test]
fn a_tab_a_page_opened_is_loaded_as_that_pages() {
    use crate::ipc::{self, IpcMessage};
    use crate::{NavInitiator, UserEvent};
    const PAGES: &str = "lax=1";
    for mode in MODES {
        for per_tab in [false, true] {
            for case in ["workspace", "copy", "select", "menu link", "typed", "typed copy", "back", "typed back", "twice"] {
                let what = format!("{mode:?} per_tab={per_tab} {case}");
                let (port, seen) = two_site_server();
                let (ours, other) = (format!("http://127.0.0.1:{port}"), format!("http://localhost:{port}"));
                let (state, _dir) = crate::internal_nav_tests::state_with_tab(&format!("{other}/open"));
                let a = state.lock().unwrap().shell.get_active_tab().map(|t| t.id).expect("tab a");
                let jar = Arc::new(rustkit_net::CookieJar::new());
                let views = std::cell::RefCell::new(TabViews::new(per_tab, Some(a), make_in(mode, &jar)));
                let chrome = QuietChrome;
                let turn = || crate::reconcile_tab_views(&views, &state, || Some(make_in(mode, &jar)), &chrome);
                let send = |msg: IpcMessage| {
                    let r = ipc::commands::handle_message(&state, msg);
                    assert!(matches!(r, ipc::IpcResponse::Success { .. }), "{what}");
                };
                // One event as the loop handles it, and the page it shows once loaded.
                let handle = |event: UserEvent| {
                    let shown = turn();
                    match event {
                        UserEvent::Navigate(url, by) => {
                            crate::on_navigate(&views, url, by, &state, &*shown, &chrome);
                        }
                        UserEvent::NavigateTab(tab, url, by) => {
                            crate::on_navigate_tab(&views, tab, url, by, &state, &*shown, &chrome);
                        }
                        UserEvent::ShowSelectedTab(tab) => {
                            crate::on_show_selected_tab(&views, &state, &shown, &chrome, tab);
                        }
                        other => panic!("{what}: {other:?}"),
                    }
                    let deadline = Instant::now() + EVENT_LIMIT;
                    while rk(&shown).step_load() {
                        assert!(Instant::now() < deadline, "{what}: the page did not load");
                    }
                    shown
                };
                let echoes = |n: usize| {
                    let deadline = Instant::now() + EVENT_LIMIT;
                    while seen.lock().unwrap().len() < n && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    seen.lock().unwrap().clone()
                };
                let typed = |url: String| handle(UserEvent::Navigate(url, NavInitiator::Browser));
                // Until the page asked for last is there, and in the tab's history.
                let arrived = |shown: &UnifiedContentWebView| {
                    let deadline = Instant::now() + EVENT_LIMIT;
                    loop {
                        let _ = rk(shown).take_chrome_updates();
                        if !rk(shown).step_load() && !rk(shown).page_loading() {
                            break;
                        }
                        assert!(Instant::now() < deadline, "{what}: the page did not load");
                        std::thread::sleep(Duration::from_millis(5));
                    }
                };
                let back = |shown: &UnifiedContentWebView| {
                    arrived(shown);
                    assert!(rk(shown).nav_back(), "{what}: nowhere to go back to");
                    arrived(shown);
                };

                // Our site's cookies, then the other site's page.
                let shown = typed(format!("{ours}/set"));
                assert_eq!(read_until(&shown, "document.title", |t| t == "/set"), "/set", "{what}");
                let shown = typed(format!("{other}/open"));
                assert_eq!(read_until(&shown, "document.title", |t| t == "/open"), "/open", "{what}");
                if case == "typed" {
                    typed(format!("{ours}/echo"));
                    assert_eq!(echoes(1), ["strict=1; lax=1"], "{what}");
                    continue;
                }
                if case == "typed copy" {
                    // In a new tab, which has the typed address at once; a tab with a page keeps that page's address
                    // until the next one has come.
                    send(IpcMessage::CreateTab { url: None });
                    typed(format!("{ours}/echo"));
                    assert_eq!(echoes(1).len(), 1, "{what}");
                    let id = state.lock().unwrap().shell.get_active_tab().map(|t| t.id.0.to_string()).expect("a tab");
                    send(IpcMessage::DuplicateTab { id });
                    handle(crate::active_tab_event(&state).expect("the copy"));
                    assert_eq!(echoes(2), ["strict=1; lax=1", "strict=1; lax=1"], "{what}");
                    continue;
                }
                if case == "typed back" {
                    // Its page has to be there before the next: one that never came is no entry.
                    arrived(&typed(format!("{ours}/echo")));
                    assert_eq!(echoes(1).len(), 1, "{what}");
                    back(&typed(format!("{other}/away")));
                    assert_eq!(echoes(2), ["strict=1; lax=1", "strict=1; lax=1"], "{what}: from another site's page");
                    continue;
                }
                if case == "twice" {
                    // One address, first from the other site's page, later typed: each entry keeps its own.
                    let all = "strict=1; lax=1";
                    arrived(&handle(UserEvent::Navigate(format!("{ours}/echo"), NavInitiator::Page)));
                    arrived(&typed(format!("{other}/away")));
                    let shown = typed(format!("{ours}/echo"));
                    back(&shown);
                    assert_eq!(echoes(2), [PAGES, all], "{what}");
                    back(&shown);
                    assert_eq!(echoes(3), [PAGES, all, PAGES], "{what}: the first entry");
                    assert!(rk(&shown).nav_reload(), "{what}");
                    arrived(&shown);
                    assert_eq!(echoes(4), [PAGES, all, PAGES, PAGES], "{what}: loaded again");
                    for _ in 0..2 {
                        assert!(rk(&shown).nav_forward(), "{what}: nowhere to go forward to");
                        arrived(&shown);
                    }
                    assert_eq!(echoes(5), [PAGES, all, PAGES, PAGES, all], "{what}: the later entry");
                    continue;
                }
                if case == "menu link" {
                    send(IpcMessage::CreateTab { url: Some(format!("{ours}/echo")) });
                    handle(crate::created_tab_event(Some(format!("{ours}/echo"))));
                    assert_eq!(echoes(1), [PAGES], "{what}");
                    continue;
                }
                // Its link opens tab b at our site.
                rk(&shown).mouse_down_at_point(50.0, 20.0);
                rk(&shown).click_at_point(50.0, 20.0);
                let deadline = Instant::now() + EVENT_LIMIT;
                let open = loop {
                    if let Some(open) = rk(&shown).take_open_requests().pop() {
                        break open;
                    }
                    assert!(Instant::now() < deadline, "{what}: no tab was asked for");
                    std::thread::sleep(Duration::from_millis(20));
                };
                let b = crate::on_open_request(&views, &state, rk(&shown), &open).expect("tab b made");
                let first = UserEvent::NavigateTab(b.0, open.url.clone(), NavInitiator::Page);
                if case == "select" {
                    // The user is on tab a before tab b loads, and selects tab b later.
                    send(IpcMessage::ActivateTab { id: a.0.to_string() });
                    handle(UserEvent::ShowSelectedTab(a.0));
                    handle(first);
                    assert!(seen.lock().unwrap().is_empty(), "{what}: tab b is not shown");
                    send(IpcMessage::ActivateTab { id: b.0.to_string() });
                    handle(UserEvent::ShowSelectedTab(b.0));
                    assert_eq!(echoes(1), [PAGES], "{what}");
                    continue;
                }
                handle(first);
                assert_eq!(echoes(1), [PAGES], "{what}: the new tab");
                if case == "copy" {
                    send(IpcMessage::DuplicateTab { id: b.0.to_string() });
                    handle(crate::active_tab_event(&state).expect("the copy"));
                    assert_eq!(echoes(2), [PAGES, PAGES], "{what}");
                    continue;
                }
                if case == "back" {
                    arrived(&turn());
                    back(&typed(format!("{ours}/away")));
                    assert_eq!(echoes(2), [PAGES, PAGES], "{what}");
                    continue;
                }
                let home = state.lock().unwrap().shell.get_active_workspace().map(|w| w.id).expect("a workspace");
                let away = state.lock().unwrap().shell.create_workspace("away".into());
                send(IpcMessage::ActivateWorkspace { id: away.0.to_string() });
                send(IpcMessage::CreateTab { url: Some(format!("{ours}/away")) });
                typed(format!("{ours}/away"));
                let before = crate::tab_close_lifecycle::current_active_tab(&state);
                send(IpcMessage::ActivateWorkspace { id: home.0.to_string() });
                handle(crate::tab_close_lifecycle::active_tab_change_event(&state, before).expect("tab b again"));
                // A tab with a view of its own is not loaded again.
                let want = if per_tab { vec![PAGES] } else { vec![PAGES, PAGES] };
                assert_eq!(echoes(want.len()), want, "{what}");
            }
        }
    }
}

/// Serves a page for any path, titled with the path.
fn titled_server() -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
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
            let path = String::from_utf8_lossy(&request).split_whitespace().nth(1).unwrap_or("/").to_string();
            // WINDOW-CLOSE: /closes asks to close its tab from its first script.
            let script = if path == "/closes" { "<script>window.first = String((close(), closed));</script>" } else { "" };
            let body = format!("<!doctype html><title>{path}</title><p>{path}{script}");
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// Steps `shown`'s load (an inline page loads only when stepped), passing its reports to
/// `report`, until its load is over and its title is `path`.
fn titled(shown: &UnifiedContentWebView, path: &str, what: &str, report: &dyn Fn(&UnifiedContentWebView)) {
    let deadline = Instant::now() + EVENT_LIMIT;
    loop {
        let busy = rk(shown).step_load() | rk(shown).page_loading();
        report(shown);
        let title = read(shown, "document.title");
        if !busy && title == path {
            return;
        }
        assert!(Instant::now() < deadline, "{what}: {path} did not load (title {title:?})");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// WINDOW-CLOSE (R2 on #2417): a page does not close a tab the person locked, as "Close other
/// tabs" leaves it. Run by `cargo test -p hiwave-app --features rustkit --bin hiwave a_page_closes`.
#[test]
fn a_page_closes_no_locked_tab() {
    use crate::page_close::{answer, Answer, LOCKED};
    let (state, _dir) = crate::internal_nav_tests::state_with_tab("https://a.test/");
    let a = state.lock().unwrap().shell.get_active_tab().map(|t| t.id).expect("tab a");
    let _ = crate::ipc::commands::handle_message(
        &state,
        crate::ipc::IpcMessage::CreateTab { url: Some("https://b.test/".to_string()) },
    );
    let b = state.lock().unwrap().shell.list_tabs(None).into_iter().map(|t| t.id).find(|id| *id != a).expect("tab b");
    let opened = rustkit_engine::CloseRights { opened_by_page: true, one_document: true };
    assert!(matches!(answer(&state, b, opened), Answer::Close(_)), "unlocked");
    state.lock().unwrap().lock_tab(b).expect("lock b");
    assert_eq!(answer(&state, b, opened), Answer::Keep(LOCKED));
}

/// WINDOW-CLOSE (R1 on #2417): a tab a page opened is told so before its load, so its first
/// script may close it. Until then a new view, or a shared one that showed another tab, had the
/// rights it was made with until its next turn. Content-thread pages, view per tab off and on.
/// Run by `cargo test -p hiwave-app --features rustkit --bin hiwave a_page_closes`.
#[test]
fn a_page_closes_its_tab_from_its_first_script() {
    use crate::NavInitiator;
    let mode = Mode::ContentThread;
    for per_tab in [false, true] {
        let what = format!("per_tab={per_tab}");
        let base = titled_server();
        let (state, _dir) = crate::internal_nav_tests::state_with_tab(&format!("{base}/a"));
        let a = state.lock().unwrap().shell.get_active_tab().map(|t| t.id).expect("tab a");
        let views = std::cell::RefCell::new(TabViews::new(per_tab, Some(a), make(mode)));
        let chrome = QuietChrome;
        let turn = || crate::reconcile_tab_views(&views, &state, || Some(make(mode)), &chrome);
        let report = |shown: &UnifiedContentWebView| {
            let updates = rk(shown).take_chrome_updates();
            if let Some(tab) = rk(shown).page_tab() {
                crate::address_bar::on_tab_page_update(&state, &chrome, tab, &updates);
            }
        };
        // Tab a, typed, with two entries: its rights (may not close) stay with a shared view.
        for path in ["/a", "/a2"] {
            let shown = turn();
            crate::on_navigate(&views, format!("{base}{path}"), NavInitiator::Page, &state, &*shown, &chrome);
            titled(&shown, path, &what, &report);
            assert_eq!(crate::page_close::turn(rk(&shown), rk(&shown).page_tab(), &state), None, "{what}");
        }
        let open = rustkit_engine::OpenRequest {
            url: format!("{base}/closes"),
            opener: true,
            initiator: "kind=open".into(),
            post: None,
            from: None,
        };
        let shown = turn();
        let b = crate::on_open_request(&views, &state, rk(&shown), &open).expect("tab b made");
        let shown = turn();
        crate::on_navigate_tab(&views, b.0, open.url.clone(), NavInitiator::Page, &state, &*shown, &chrome);
        titled(&shown, "/closes", &what, &report);
        assert_eq!(read(&shown, "window.first"), "true", "{what}: window.closed in the first script");
    }
}

/// WINDOW-CLOSE (R1 on #2417): the chrome runs the close script later, so it acts on the tab as
/// the chrome then shows it: the opener is selected only if the tab is still shown. The tab is
/// closed even when the strip does not hold it: another workspace's, or one closed already
/// (R2 on #2453). Run by
/// `cargo test -p hiwave-app --features rustkit --bin hiwave a_page_closes`.
#[test]
fn a_page_closes_its_tab_as_the_chrome_shows_it_then() {
    use crate::page_close::{answer, Answer};
    let (state, _dir) = crate::internal_nav_tests::state_with_tab("https://a.test/");
    let a = state.lock().unwrap().shell.get_active_tab().map(|t| t.id).expect("tab a");
    let _ = crate::ipc::commands::handle_message(
        &state,
        crate::ipc::IpcMessage::CreateTab { url: Some("https://b.test/".to_string()) },
    );
    let b = state.lock().unwrap().shell.list_tabs(None).into_iter().map(|t| t.id).find(|id| *id != a).expect("tab b");
    state.lock().unwrap().opened_from.insert(b, a);
    let opened = rustkit_engine::CloseRights { opened_by_page: true, one_document: true };
    let Answer::Close(script) = answer(&state, b, opened) else { panic!("tab b stays") };
    // Tabs c and d in another workspace, d opened by c's page: the strip does not hold them.
    let more = |url: &str| {
        let _ = crate::ipc::commands::handle_message(&state, crate::ipc::IpcMessage::CreateTab { url: Some(url.to_string()) });
        state.lock().unwrap().shell.get_active_tab().map(|t| t.id).expect("a tab")
    };
    let (c, d) = (more("https://c.test/"), more("https://d.test/"));
    {
        let mut s = state.lock().unwrap();
        let other = s.shell.create_workspace("other".into());
        for tab in [c, d] {
            s.shell.move_tab_to_workspace(tab, other).expect("moved");
        }
        s.opened_from.insert(d, c);
    }
    let Answer::Close(other) = answer(&state, d, opened) else { panic!("tab d stays") };
    let (a, b, d) = (a.0, b.0, d.0);
    for (strip, script, want) in [
        (format!("<div class='tab' data-id='{a}'></div><div class='tab active' data-id='{b}'></div>"), &script, format!("activate_tab:{a},close_tab:{b}")),
        (format!("<div class='tab active' data-id='{a}'></div><div class='tab' data-id='{b}'></div>"), &script, format!("close_tab:{b}")),
        // Closed by the person already: closing it again does nothing.
        (format!("<div class='tab active' data-id='{a}'></div>"), &script, format!("close_tab:{b}")),
        (format!("<div class='tab active' data-id='{a}'></div><div class='tab' data-id='{b}'></div>"), &other, format!("close_tab:{d}")),
    ] {
        let chrome = make(Mode::Inline);
        load(&chrome, &format!("<body>{strip}<script>var calls = []; function sendIpc(c, m) {{ calls.push(c + ':' + m.id); }}</script>"));
        let _ = rk(&chrome).read_for_test(script);
        assert_eq!(read(&chrome, "calls.join()"), want, "{strip}");
    }
    // And the shell closes it in its workspace.
    let closed = crate::ipc::commands::handle_message(&state, crate::ipc::IpcMessage::CloseTab { id: d.to_string() });
    assert!(matches!(closed, crate::ipc::IpcResponse::Success { .. }));
    assert!(state.lock().unwrap().shell.get_tab(hiwave_core::types::TabId(d)).is_none(), "tab d is gone");
}

/// WINDOW-CLOSE (`tools/parity_oracle/window_close_cases.json`, Chrome for Testing
/// 148.0.7778.216): a page's `window.close()` closes a tab a page opened, with two history
/// entries too, and the opener is shown again; a tab the person opened closes only with one
/// entry; the window's last tab never closes. Through the event loop's own handlers
/// (`reconcile_tab_views` each turn, `on_open_request`, `on_navigate_tab`, `page_close::turn`,
/// the chrome's tab IPC), flag off (the default) and on, content-thread pages (the shipped
/// default). Inline pages (`HIWAVE_CONTENT_THREAD=0`) are left out: their tab's address never
/// follows a page's own navigation, on develop too (row INLINE-TAB-ADDRESS).
#[test]
fn a_page_closes_only_the_tabs_chrome_lets_it() {
    use crate::ipc::{self, IpcMessage};
    use crate::NavInitiator;
    for mode in [Mode::ContentThread] {
        for per_tab in [false, true] {
            let what = format!("{mode:?} per_tab={per_tab}");
            let base = titled_server();
            let (state, _dir) = crate::internal_nav_tests::state_with_tab(&format!("{base}/a"));
            let a = state.lock().unwrap().shell.get_active_tab().map(|t| t.id).expect("tab a");
            let views = std::cell::RefCell::new(TabViews::new(per_tab, Some(a), make(mode)));
            let chrome = QuietChrome;
            let turn = || crate::reconcile_tab_views(&views, &state, || Some(make(mode)), &chrome);
            let active = || state.lock().unwrap().shell.get_active_tab().map(|t| t.id).expect("a tab");
            let tabs = || state.lock().unwrap().shell.list_tabs(None).len();
            // The page's reports reach its tab, as `UserEvent::TabPageUpdate` takes them: a shared
            // view shows a tab again from the address saved here.
            let report = |shown: &UnifiedContentWebView| {
                let updates = rk(shown).take_chrome_updates();
                if let Some(tab) = rk(shown).page_tab() {
                    crate::address_bar::on_tab_page_update(&state, &chrome, tab, &updates);
                }
            };
            // The shown page once it is `path`, its load over and in the tab's history. The load is
            // stepped while waiting: an inline page loads only when stepped.
            let at = |path: &str| {
                let shown = turn();
                titled(&shown, path, &what, &report);
                // And in its tab's address, as the event loop's turns bring it: a shared view
                // shows the tab again from there.
                let deadline = Instant::now() + EVENT_LIMIT;
                while !crate::internal_nav_tests::active_tab_url(&state).ends_with(path) {
                    assert!(Instant::now() < deadline, "{what}: the tab's address never became {path}");
                    let _ = rk(&shown).process_events();
                    report(&shown);
                    std::thread::sleep(Duration::from_millis(5));
                }
                shown
            };
            let go = |path: &str| {
                let shown = turn();
                crate::on_navigate(&views, format!("{base}{path}"), NavInitiator::Page, &state, &*shown, &chrome);
                at(path)
            };
            // The shown page calls window.close(); what `window.closed` read at once, and the
            // chrome's answer: the tab it closed and selected, else None.
            let close = |shown: &Arc<UnifiedContentWebView>| {
                let tab = rk(shown).page_tab();
                assert_eq!(crate::page_close::turn(rk(shown), tab, &state), None, "{what}: nothing asked yet");
                let closed = read(shown, "(window.close(), window.closed)");
                let deadline = Instant::now() + Duration::from_secs(2);
                let script = loop {
                    let _ = rk(shown).process_events();
                    if let Some(script) = crate::page_close::turn(rk(shown), tab, &state) {
                        break Some(script);
                    }
                    if Instant::now() >= deadline {
                        break None;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                };
                for call in script.iter().flat_map(|s| s.split("sendIpc('").skip(1)) {
                    let id = call.split("id: '").nth(1).and_then(|r| r.split('\'').next()).expect("an id").to_string();
                    let msg = match call.split('\'').next() {
                        Some("activate_tab") => IpcMessage::ActivateTab { id },
                        Some("close_tab") => IpcMessage::CloseTab { id },
                        other => panic!("{what}: {other:?}"),
                    };
                    assert!(matches!(ipc::commands::handle_message(&state, msg), ipc::IpcResponse::Success { .. }), "{what}");
                }
                if script.is_some() {
                    let shown = turn();
                    crate::on_show_selected_tab(&views, &state, &shown, &chrome, active().0);
                }
                (closed, script.is_some())
            };

            // Tab a, typed, with a second entry: its page may not close it.
            go("/a");
            let shown = go("/a2");
            assert_eq!(close(&shown), ("false".into(), false), "{what}: tab a");

            // Tab a's page opens tab b, which goes on to a second page and closes itself:
            // a page opened it, so it closes, and tab a is shown again.
            let open = rustkit_engine::OpenRequest {
                url: format!("{base}/b"),
                opener: true,
                initiator: "kind=open".into(),
                post: None,
                from: None,
            };
            let b = crate::on_open_request(&views, &state, rk(&shown), &open).expect("tab b made");
            let shown = turn();
            crate::on_navigate_tab(&views, b.0, open.url.clone(), NavInitiator::Page, &state, &*shown, &chrome);
            at("/b");
            let shown = go("/b2");
            assert_eq!(close(&shown), ("true".into(), true), "{what}: tab b");
            assert_eq!((tabs(), active()), (1, a), "{what}: tab b is gone and tab a is shown");
            titled(&turn(), "/a2", &format!("{what}: tab a's page"), &report);

            // The window's last tab, with one entry of its own: it stays, and its page hears so.
            let (state1, _dir1) = crate::internal_nav_tests::state_with_tab(&format!("{base}/one"));
            let one = state1.lock().unwrap().shell.get_active_tab().map(|t| t.id).expect("tab");
            let views1 = std::cell::RefCell::new(TabViews::new(per_tab, Some(one), make(mode)));
            let shown = crate::reconcile_tab_views(&views1, &state1, || Some(make(mode)), &chrome);
            crate::on_navigate(&views1, format!("{base}/one"), NavInitiator::Page, &state1, &*shown, &chrome);
            // Its reports are taken (the content thread's load state comes with them) and dropped.
            titled(&shown, "/one", &what, &|v: &UnifiedContentWebView| drop(rk(v).take_chrome_updates()));
            let tab = rk(&shown).page_tab();
            let _ = crate::page_close::turn(rk(&shown), tab, &state1);
            assert_eq!(read(&shown, "(window.close(), window.closed)"), "true", "{what}: one entry may close");
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                let _ = rk(&shown).process_events();
                assert_eq!(crate::page_close::turn(rk(&shown), tab, &state1), None, "{what}: the last tab");
                std::thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(read_until(&shown, "window.closed", |t| t == "false"), "false", "{what}: kept open");
            assert_eq!(state1.lock().unwrap().shell.list_tabs(None).len(), 1, "{what}");
        }
    }
}
