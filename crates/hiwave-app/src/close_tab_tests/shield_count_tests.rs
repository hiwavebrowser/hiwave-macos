//! The shield badge and the sidebar show how many requests were blocked on the shown page. They read
//! 0 on every site: the count came from the app's own blocker, which no page's request reaches.

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use rustkit_viewhost::Bounds;

use super::App;
use crate::ipc::{self, IpcMessage};
use crate::webview_rustkit::RustKitView;

/// `/ads`: a page with three requests the built-in rules block. `/hops`: one whose script is led to such a request
/// in two redirects. Anything else: a page with none.
fn server() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let to = match &buf[..n] {
                asked if asked.starts_with(b"GET /out/1") => Some("/out/2"),
                asked if asked.starts_with(b"GET /out/2") => Some("https://doubleclick.net/a.js"),
                _ => None,
            };
            if let Some(to) = to {
                let _ = write!(stream, "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                continue;
            }
            let body = if buf[..n].starts_with(b"GET /hops") {
                "<title>hops</title><script src='/out/1'></script><p>page</p>"
            } else if buf[..n].starts_with(b"GET /ads") {
                "<title>ads</title><script src='https://doubleclick.net/a.js'></script>\
                 <script src='https://doubleclick.net/b.js'></script>\
                 <script src='https://googlesyndication.com/c.js'></script><p>page</p>"
            } else {
                "<title>plain</title><p>page</p>"
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn load(view: &RustKitView, url: &str) {
    let _ = view.take_chrome_updates();
    view.wry_load_url(url).expect("load");
    let deadline = Instant::now() + Duration::from_secs(30);
    // The page is on the content thread: its load ends when the view reports so.
    while view.take_chrome_updates().loading != Some(false) {
        assert!(Instant::now() < deadline, "the page did not load");
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl App {
    fn shielded_view(&self) -> RustKitView {
        RustKitView::headless_shielded(Bounds::new(0, 0, 800, 600), crate::content_shield_of(&self.state))
    }

    /// The badge and the sidebar after the event loop's turn with `view` shown.
    fn badge(&self, view: &RustKitView) -> (String, String) {
        crate::note_page_blocks(view, &self.state, &self.chrome);
        self.end_turn();
        (
            self.chrome.read("document.getElementById('shieldCount').textContent"),
            self.chrome.read("document.getElementById('sidebarShieldBadge').textContent"),
        )
    }
}

fn both(text: &str) -> (String, String) {
    (text.to_string(), text.to_string())
}

#[test]
fn the_badge_counts_the_shown_pages_blocked_requests_once_each() {
    let app = App::with_tabs(1);
    let at = server();
    let (shown, other) = (app.shielded_view(), app.shielded_view());
    load(&shown, &format!("{at}/ads"));
    assert_eq!(app.badge(&shown), both("3"));
    assert!(app.chrome.read("document.getElementById('shieldBtn').title").contains("3 requests blocked on this page"));

    // Another tab's page has its own number.
    load(&other, &format!("{at}/plain"));
    assert_eq!(app.badge(&other), both("0"));
    assert_eq!(app.badge(&shown), both("3"));

    load(&shown, &format!("{at}/plain"));
    assert_eq!(app.badge(&shown), both("0"), "a new page starts again");
}

#[test]
fn a_request_blocked_at_a_redirect_counts_once_on_the_badge() {
    let app = App::with_tabs(1);
    let view = app.shielded_view();
    load(&view, &format!("{}/hops", server()));
    assert_eq!(app.badge(&view), both("1"));
}

#[test]
fn an_excepted_site_and_a_shield_turned_off_say_off() {
    let app = App::with_tabs(1);
    let at = server();
    let view = app.shielded_view();
    let except = |allowed| {
        let msg = IpcMessage::SetShieldSiteException { site: "127.0.0.1".into(), allowed };
        let _ = ipc::commands::handle_message(&app.state, msg);
        crate::sync_shield_to_chrome(&app.state, &app.chrome);
    };
    except(true);
    load(&view, &format!("{at}/ads"));
    assert_eq!(app.badge(&view), both("Off"), "the site is excepted");
    except(false);
    load(&view, &format!("{at}/ads"));
    assert_eq!(app.badge(&view), both("3"));
    let _ = ipc::commands::handle_message(&app.state, IpcMessage::ToggleShield { enabled: false });
    crate::sync_shield_to_chrome(&app.state, &app.chrome);
    assert_eq!(app.badge(&view), both("Off"), "the shield is off");
}
