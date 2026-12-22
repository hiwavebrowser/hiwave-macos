//! What a page hears when it is shown and when it is left, as in Chrome for Testing 148.0.7778.216
//! (docs/diagnostics/2026-12-21/unload_cft148.json, unload_probe.mjs), and what it sends then.
//!
//! `beforeunload` is not fired yet, so its rows are not judged.

use super::*;
use std::io::{Read, Write};
use std::sync::Mutex;

const CHROME: &str = include_str!("../../../../docs/diagnostics/2026-12-21/unload_cft148.json");

/// A frame logs through a function of its page, not through `sessionStorage`: in Chrome the two share it, but a frame
/// here still has a separate one (a bug of its own, not what these tests are about).
const LOGGER: &str = r#"function note(s) { if (window !== top) return top.note(s); sessionStorage.log = (sessionStorage.log || '') + s + '\n'; }
var who = window === top ? 'page' : 'frame';
function facts(e) { return [document.visibilityState, 'persisted' in e ? 'persisted=' + e.persisted : '', e.isTrusted, e.bubbles, e.cancelable, e.target === document ? 'document' : 'window', e.constructor.name].join(' '); }
['pageshow', 'pagehide', 'unload'].forEach(function (t) { addEventListener(t, function (e) { note(who + ' ' + t + ' ' + facts(e)); }); });
document.addEventListener('visibilitychange', function (e) { note(who + ' visibilitychange ' + facts(e)); });"#;

type Seen = Arc<Mutex<Vec<String>>>;

fn serve(page: String) -> (u16, Seen) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Seen::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]).to_string();
            let mut words = head.split_whitespace();
            let (method, path) = (words.next().unwrap_or(""), words.next().unwrap_or("/"));
            log.lock().unwrap().push(format!("{method} {path}"));
            let body = match path {
                "/" => page.clone(),
                "/frame" => format!("<!doctype html><script>{LOGGER}</script>"),
                _ => "<title>two</title>".to_string(),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (port, seen)
}

struct Page {
    engine: Engine,
    view: EngineViewId,
    rt: tokio::runtime::Runtime,
    port: u16,
    seen: Seen,
}

fn open(page: String) -> Page {
    let (port, seen) = serve(page);
    let mut engine = Engine::new(EngineConfig { nested_contexts: true, ..EngineConfig::default() }).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let mut page = Page { engine, view, rt, port, seen };
    page.go("/");
    page
}

impl Page {
    fn go(&mut self, path: &str) {
        let url = Url::parse(&format!("http://127.0.0.1:{}{path}", self.port)).unwrap();
        self.rt.block_on(self.engine.load_url(self.view, url)).expect("loads");
        for _ in 0..8 {
            self.rt.block_on(self.engine.pump_live(self.view, 25));
        }
    }

    fn js(&mut self, script: &str) -> String {
        let out = self.engine.execute_script(self.view, script).unwrap();
        out.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&out).replace("\\n", "\n")
    }

    fn take_log(&mut self) -> Vec<String> {
        let log = self.js("(function () { var l = sessionStorage.log || ''; sessionStorage.log = ''; return l; })()");
        log.lines().filter(|l| !l.is_empty()).map(str::to_string).collect()
    }

    /// Whether the server gets `line` within five seconds.
    fn hears(&self, line: &str) -> bool {
        (0..200).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(25));
            self.seen.lock().unwrap().iter().any(|l| l == line)
        })
    }
}

fn chrome(row: &str) -> Vec<String> {
    let all: serde_json::Value = serde_json::from_str(CHROME).unwrap();
    let judged = |l: &&str| !l.contains(" beforeunload ") && !l.contains(" load ");
    all["rows"][row]["log"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).filter(judged).map(str::to_string).collect()
}

#[test]
fn a_page_and_its_frame_hear_chromes_events_in_chromes_order() {
    let mut page = open(format!("<!doctype html><iframe src=\"/frame\"></iframe><script>{LOGGER}</script>"));
    // A frame's document comes in after the page's `load` here, so the two are compared apart.
    let (shown, want) = (page.take_log(), chrome("load"));
    for who in ["page ", "frame "] {
        let of = |log: &[String]| log.iter().filter(|l| l.starts_with(who)).cloned().collect::<Vec<_>>();
        assert_eq!(of(&shown), of(&want), "{who}");
    }
    page.go("/two");
    assert_eq!(page.take_log(), chrome("navigate"));
}

#[test]
fn what_a_page_sends_while_it_is_left_goes_out() {
    let mut page = open(
        "<!doctype html><script>addEventListener('pagehide', function () { navigator.sendBeacon('/beacon', 'x'); \
         fetch('/kept', { method: 'POST', body: 'x', keepalive: true }); fetch('/plain'); }); \
         addEventListener('unload', function () { navigator.sendBeacon('/last', 'x'); });</script>"
            .into(),
    );
    page.go("/two");
    for line in ["POST /beacon", "POST /kept", "GET /plain", "POST /last"] {
        assert!(page.hears(line), "{line}: {:?}", page.seen.lock().unwrap());
    }
}

#[test]
fn a_handler_that_never_returns_does_not_hold_the_next_page() {
    let mut page = open("<!doctype html><script>addEventListener('pagehide', function () { for (;;) {} });</script>".into());
    let started = std::time::Instant::now();
    page.go("/two");
    assert_eq!(page.js("document.title"), "two");
    assert!(started.elapsed() < std::time::Duration::from_secs(8), "{:?}", started.elapsed());
}

#[test]
fn a_closed_view_is_left_too() {
    let mut page =
        open("<!doctype html><script>addEventListener('pagehide', function () { navigator.sendBeacon('/closed', 'x'); });</script>".into());
    page.engine.unload_document(page.view);
    page.engine.destroy_view(page.view).unwrap();
    assert!(page.hears("POST /closed"), "{:?}", page.seen.lock().unwrap());
}
