//! A response is shown by its type, however the page came to be opened (`rustkit_net::document_type`).
//! Runs in the headless engine suite (`cargo test -p rustkit-engine --lib --features headless document_type`).

use super::error_page_script_tests::{serve, Server};
use super::*;

/// The same markup under every type: `#m` is there only when it was parsed.
const BODY: &str = "<!doctype html><title>parsed</title><b id=m>text</b>";

fn site(path: &str, _: &str) -> (u16, &'static str, Vec<(&'static str, &'static str)>, String) {
    let attachment = ("Content-Disposition", "attachment; filename=a.html");
    let (status, content_type, headers) = match path {
        "/start" => (200, "text/html", vec![]),
        "/page" => (200, "text/html", vec![]),
        "/text" => (200, "text/plain", vec![]),
        "/json" => (200, "application/json", vec![]),
        "/xml" => (200, "application/xml", vec![]),
        "/svg" => (200, "image/svg+xml", vec![]),
        "/image" => (200, "image/png", vec![]),
        "/zip" => (200, "application/zip", vec![]),
        "/attached" => (200, "text/html", vec![attachment]),
        "/untyped" => (200, "", vec![]),
        "/untyped-nosniff" => (200, "", vec![("X-Content-Type-Options", "nosniff")]),
        "/404-page" => (404, "text/html", vec![]),
        "/404-text" => (404, "text/plain", vec![]),
        "/500-json" => (500, "application/json", vec![]),
        "/404-attached" => (404, "text/html", vec![attachment]),
        "/to-text" => (302, "text/html", vec![("Location", "/text")]),
        "/to-page" => (302, "text/plain", vec![("Location", "/page")]),
        "/nothing" => return (204, "text/plain", vec![], String::new()),
        "/lines" => return (200, "text/plain", vec![], "\nsecond\n".into()),
        "/kept" => (200, "text/plain", vec![("Cache-Control", "max-age=600")]),
        "/frames" => {
            let frames = ["page", "text", "json", "xml", "attached", "untyped", "untyped-nosniff", "nothing"];
            let frames: String = frames.iter().map(|f| format!("<iframe id={f} src=/{f}></iframe>")).collect();
            return (200, "text/html", vec![], format!("<!doctype html>{frames}"));
        }
        "/form" => return (200, "text/html", vec![], "<form id=f method=post action=/text><input name=a value=1></form>".into()),
        _ => (404, "text/plain", vec![]),
    };
    (status, content_type, headers, if path == "/start" { "<p id=start>start".into() } else { BODY.into() })
}

struct Page {
    engine: Engine,
    id: EngineViewId,
    rt: tokio::runtime::Runtime,
    server: Server,
}

/// What the view shows.
#[derive(Debug, PartialEq)]
enum Shown {
    /// The body, parsed.
    Parsed,
    /// The body's text.
    Text,
    Image,
    /// The page before.
    Start,
}

impl Page {
    fn open() -> Page {
        let mut engine = Engine::new(EngineConfig { nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() }).expect("engine");
        let id = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let mut page = Page { engine, id, rt, server: serve(site) };
        page.go("/start");
        page
    }

    fn go(&mut self, path: &str) {
        let url = self.server.url(path);
        let _ = self.rt.block_on(self.engine.load_url(self.id, url));
    }

    fn read(&mut self, expr: &str) -> String {
        self.engine.execute_script(self.id, &format!("String({expr})")).unwrap()
    }

    fn shown(&mut self) -> Shown {
        let read = self.read(
            "(function (d) { return d.getElementById('start') ? 'start' : d.getElementById('m') ? 'parsed' : d.querySelector('img') ? 'image' \
             : d.querySelector('pre') ? 'text' + (d.querySelector('pre').textContent.indexOf('<b id=m>') > 0) : 'nothing'; })(document)",
        );
        match read.as_str() {
            r#"String("start")"# => Shown::Start,
            r#"String("parsed")"# => Shown::Parsed,
            r#"String("texttrue")"# => Shown::Text,
            r#"String("image")"# => Shown::Image,
            other => panic!("{other}"),
        }
    }

}

#[test]
fn a_page_is_what_its_responses_type_says() {
    for (path, want) in [
        ("/page", Shown::Parsed),
        ("/text", Shown::Text),
        ("/json", Shown::Text),
        ("/xml", Shown::Text),
        ("/svg", Shown::Image),
        ("/image", Shown::Image),
        ("/zip", Shown::Start),
        ("/attached", Shown::Start),
        ("/untyped", Shown::Parsed),
        ("/untyped-nosniff", Shown::Text),
        // An error's page follows the same rules.
        ("/404-page", Shown::Parsed),
        ("/404-text", Shown::Text),
        ("/500-json", Shown::Text),
        ("/404-attached", Shown::Start),
        // After a redirect the last response's type counts.
        ("/to-text", Shown::Text),
        ("/to-page", Shown::Parsed),
    ] {
        let mut page = Page::open();
        page.go(path);
        assert_eq!(page.shown(), want, "{path}");
        if want == Shown::Start {
            assert!(page.engine.get_url(page.id).unwrap().path().ends_with("/start"), "{path}: the page stays at its URL");
        }
    }
}

/// Every way back to it: reload, back, forward, the cache, another view (a restored or new tab).
#[test]
fn a_page_opened_again_is_shown_the_same_way() {
    let mut page = Page::open();
    page.go("/text");
    page.rt.block_on(page.engine.reload(page.id)).unwrap();
    assert_eq!(page.shown(), Shown::Text, "reload");
    page.go("/page");
    page.rt.block_on(page.engine.go_back(page.id)).unwrap();
    assert_eq!(page.shown(), Shown::Text, "back");
    page.rt.block_on(page.engine.go_back(page.id)).unwrap();
    assert_eq!(page.shown(), Shown::Start);
    page.rt.block_on(page.engine.go_forward(page.id)).unwrap();
    assert_eq!(page.shown(), Shown::Text, "forward");
    for time in ["first", "again"] {
        page.go("/kept");
        assert_eq!(page.shown(), Shown::Text, "{time}");
        page.go("/start");
    }
    let tab = page.engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    let url = page.server.url("/text");
    page.rt.block_on(page.engine.load_url_yielding(tab, url)).unwrap();
    page.id = tab;
    assert_eq!(page.shown(), Shown::Text, "a new tab");
}

#[test]
fn a_forms_answer_is_shown_by_its_type() {
    let mut page = Page::open();
    page.go("/form");
    page.read("document.getElementById('f').submit()");
    let url = page.engine.take_script_navigation(page.id).expect("the form navigates");
    page.rt.block_on(page.engine.load_url(page.id, Url::parse(&url).unwrap())).unwrap();
    assert_eq!(page.shown(), Shown::Text);
}

#[test]
fn a_data_url_is_shown_by_its_type() {
    let mut page = Page::open();
    for (kind, want) in [("text/plain", Shown::Text), ("application/json", Shown::Text), ("text/html", Shown::Parsed)] {
        let url = Url::parse(&format!("data:{kind},{}", BODY.replace('#', "%23"))).unwrap();
        page.rt.block_on(page.engine.load_url(page.id, url)).unwrap();
        assert_eq!(page.shown(), want, "{kind}");
    }
}

#[test]
fn an_iframe_follows_the_same_rules() {
    let mut page = Page::open();
    page.go("/frames");
    let kinds = "['page', 'text', 'json', 'xml', 'untyped', 'untyped-nosniff', 'attached', 'nothing'].map(function (f) { \
        var d = document.getElementById(f).contentDocument; \
        return f + ':' + (!d ? 'none' : d.getElementById('m') ? 'parsed' : d.querySelector('pre') ? 'text' : 'blank'); }).join(' ')";
    // A frame answered with a file has no document here (Chrome's keeps its first, blank one).
    let want = r#"String("page:parsed text:text json:text xml:text untyped:parsed untyped-nosniff:text attached:none nothing:blank")"#;
    let started = std::time::Instant::now();
    let mut seen = page.read(kinds);
    // Until it is right, and then a little longer: a late frame must not change it.
    let mut settled = 0;
    while settled < 10 && started.elapsed().as_secs() < 5 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        page.rt.block_on(page.engine.pump_live(page.id, 20));
        seen = page.read(kinds);
        settled = if seen == want { settled + 1 } else { 0 };
    }
    assert_eq!(seen, want);
}

#[test]
fn a_text_keeps_its_first_empty_line() {
    let mut page = Page::open();
    page.go("/lines");
    assert_eq!(page.read("JSON.stringify(document.querySelector('pre').textContent)"), r#"String("\"\\nsecond\\n\"")"#);
}

/// A text whose body stalls is shown once it is whole; left before that, the page before stays and runs.
#[test]
fn leaving_a_text_that_stalls_keeps_the_page() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/slow.txt", listener.local_addr().unwrap())).unwrap();
    let (asked, waiting) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let _ = socket.read(&mut [0u8; 4096]);
        let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 1000\r\n\r\nfirst words");
        let _ = asked.send(());
        // Held open until the browser leaves.
        while socket.read(&mut [0u8; 16]).is_ok_and(|n| n > 0) {}
    });
    let mut page = Page::open();
    let canceller = page.engine.nav_canceller(page.id).expect("canceller");
    let leave = std::thread::spawn(move || {
        waiting.recv_timeout(std::time::Duration::from_secs(10)).expect("the text was asked for");
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(canceller.cancel_current(), "it was still loading");
    });
    let started = std::time::Instant::now();
    page.rt.block_on(page.engine.load_url(page.id, url)).expect("a cancelled load is not an error");
    leave.join().unwrap();
    assert!(started.elapsed().as_secs() < 10, "the load ended with the cancel");
    assert_eq!(page.shown(), Shown::Start);
    assert!(page.engine.get_url(page.id).unwrap().path().ends_with("/start"));
    page.go("/page");
    assert_eq!(page.shown(), Shown::Parsed, "and the next page loads");
}
