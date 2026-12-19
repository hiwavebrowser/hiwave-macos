//! CLEAR-DATA-COOKIES: clearing browsing data with "Cookies"
//! empties the content engine's cookie jar, so the next request sends none
//! (R1 nit 5 on #1828: the clear-data path never touched cookies). Both
//! threading modes: the content thread (the app's default) and the inline
//! page. Run by the app crate's suite
//! (`cargo test -p hiwave-app --bin hiwave clear_cookies_tests`), three times
//! in the batch gate.

use std::time::{Duration, Instant};

use rustkit_viewhost::Bounds;

use crate::webview_rustkit::RustKitView;

const WAIT: Duration = Duration::from_secs(30);

/// A local server: `/set` sets a cookie; any other path shows the `Cookie`
/// header it got ("none" without one), titled with its path.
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
                ("Set-Cookie: sid=signed-in; Path=/\r\n", "<title>set</title><p id=c>set</p>".to_string())
            } else {
                // The title is the path, so a test sees which load it got.
                let path = request_line.split_whitespace().nth(1).unwrap_or("/").to_string();
                ("", format!("<title>{path}</title><p id=c>{cookie}</p>"))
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

/// `expr` as the page answers it, without the view's quoting.
fn read(view: &RustKitView, expr: &str) -> String {
    let raw = view.read_for_test(&format!("String({expr})"));
    let raw = raw.strip_prefix("String(").and_then(|r| r.strip_suffix(')')).unwrap_or(&raw);
    raw.trim_matches('"').to_string()
}

/// Load `url` and wait until its page (titled `title`) is the document:
/// the content thread loads on its own, so `step_load` does not wait.
fn load_url(view: &RustKitView, url: &str, title: &str) {
    view.wry_load_url(url).expect("load");
    let deadline = Instant::now() + WAIT;
    while view.step_load() {
        assert!(Instant::now() < deadline, "the page did not load");
    }
    while read(view, "document.title") != title {
        assert!(Instant::now() < deadline, "the page did not load");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The `Cookie` header the echo page got.
fn echoed(view: &RustKitView) -> String {
    read(view, "document.getElementById('c').textContent")
}

#[test]
fn clearing_cookies_empties_the_jar() {
    for content_thread in [true, false] {
        let bounds = Bounds::new(0, 0, 800, 600);
        let view = if content_thread { RustKitView::headless_content(bounds) } else { RustKitView::headless(bounds) };
        let base = cookie_server();
        load_url(&view, &format!("{base}/set"), "set");
        load_url(&view, &format!("{base}/echo1"), "/echo1");
        assert_eq!(echoed(&view), "sid=signed-in", "content_thread={content_thread}: the cookie was kept");

        assert!(view.clear_cookies(), "content_thread={content_thread}: the clear was sent");
        load_url(&view, &format!("{base}/echo2"), "/echo2");
        assert_eq!(echoed(&view), "none", "content_thread={content_thread}: the jar was cleared");
    }
}

/// The settings page's message carries the cookies box; an older sender
/// that has none keeps cookies.
#[test]
fn the_clear_message_carries_the_cookies_box() {
    use crate::ipc::IpcMessage;
    let with: IpcMessage = serde_json::from_str(
        r#"{"cmd":"clear_browsing_data","history":false,"downloads":false,"shelf":false,"cookies":true}"#,
    )
    .expect("parse");
    assert!(matches!(with, IpcMessage::ClearBrowsingData { cookies: true, .. }));
    let without: IpcMessage =
        serde_json::from_str(r#"{"cmd":"clear_browsing_data","history":true,"downloads":false,"shelf":false}"#).expect("parse");
    assert!(matches!(without, IpcMessage::ClearBrowsingData { cookies: false, history: true, .. }));
}
