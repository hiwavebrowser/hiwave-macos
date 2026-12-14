//! WEB-STORAGE-ORIGIN (#1839 R2): `sessionStorage` is the tab's.
//!
//! The app shows every tab in one content view: switching tabs navigates
//! that view to the selected tab's page (`show_selected_tab`). Chrome 148
//! (`tools/parity_oracle/web_storage_log.mjs`, "tab2 /three (new tab, same
//! origin)"): a second same-origin tab starts with an empty
//! `sessionStorage` and shares `localStorage`, and the first tab keeps its
//! own. Keyed by the view, two tabs on one origin shared one session area.
//! These run the app's own tab switch on a headless content view, as the
//! app runs it. Suite: `cargo test -p hiwave-app --bin hiwave`.

use std::time::{Duration, Instant};

use super::App;
use crate::ipc::IpcMessage;
use crate::webview_rustkit::RustKitView;
use rustkit_viewhost::Bounds;

/// One local web server answering every path with a small page.
fn server() -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut request = Vec::new();
                let mut buf = [0u8; 2048];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                // `/slow…` answers late, so a load is still going when the
                // test switches tabs.
                if request.starts_with(b"GET /slow") {
                    std::thread::sleep(Duration::from_millis(400));
                }
                let body = "<!doctype html><title>t</title><p>page</p>";
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
            });
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// Select `tab` as the chrome's click does (`activate_tab`, then the
/// `UserEvent::ShowSelectedTab` arm), and wait for its page.
fn show(app: &App, content: &RustKitView, tab: u64, path: &str) {
    app.handle(IpcMessage::ActivateTab { id: tab.to_string() });
    crate::show_selected_tab(&app.state, content, &app.chrome, tab);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if !content.step_load() {
            content.process_events();
        }
        let at = text(content, "location.pathname + '|' + document.readyState");
        if at == format!("{path}|complete") {
            return;
        }
        assert!(Instant::now() < deadline, "tab {tab} did not show {path}: {at}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `expr`'s value as text (the view answers with the value's debug form).
fn text(content: &RustKitView, expr: &str) -> String {
    let out = content.read_for_test(expr);
    out.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).map(str::to_string).unwrap_or(out)
}

fn read(content: &RustKitView) -> String {
    text(content, "String(localStorage.getItem('k')) + '|' + String(sessionStorage.getItem('s'))")
}

/// Two tabs on one origin in the one content view: the second tab does
/// not see the first's `sessionStorage`; both see `localStorage`; the
/// first tab, shown again, still has its own.
#[test]
fn two_tabs_on_one_origin_keep_their_own_session_storage() {
    let origin = server();
    let app = App::with_tabs(0);
    app.handle(IpcMessage::CreateTab { url: Some(format!("{origin}/a")) });
    let a = app.active().expect("tab a");
    app.handle(IpcMessage::CreateTab { url: Some(format!("{origin}/b")) });
    let b = app.active().expect("tab b");
    assert_ne!(a, b);
    let content = RustKitView::headless_content(Bounds::new(0, 0, 800, 600));

    show(&app, &content, a, "/a");
    content.read_for_test("localStorage.setItem('k', 'v'); sessionStorage.setItem('s', 'tab a'); 0");
    assert_eq!(read(&content), "v|tab a");

    show(&app, &content, b, "/b");
    assert_eq!(read(&content), "v|null", "Chrome 148: a second same-origin tab has its own sessionStorage");
    content.read_for_test("sessionStorage.setItem('s', 'tab b'); 0");

    show(&app, &content, a, "/a");
    assert_eq!(read(&content), "v|tab a", "the first tab keeps its own sessionStorage");
}

/// Closing a tab (the chrome's `close_tab`) drops its `sessionStorage`;
/// the tab still open keeps its own.
#[test]
fn closing_a_tab_drops_its_session_storage() {
    let origin = server();
    let app = App::with_tabs(0);
    app.handle(IpcMessage::CreateTab { url: Some(format!("{origin}/a")) });
    let a = app.active().expect("tab a");
    app.handle(IpcMessage::CreateTab { url: Some(format!("{origin}/b")) });
    let b = app.active().expect("tab b");
    let content = RustKitView::headless_content(Bounds::new(0, 0, 800, 600));

    show(&app, &content, a, "/a");
    content.read_for_test("sessionStorage.setItem('s', 'tab a'); 0");
    show(&app, &content, b, "/b");
    content.read_for_test("sessionStorage.setItem('s', 'tab b'); 0");
    assert_eq!((rustkit_engine::storage_tab_session_areas(a), rustkit_engine::storage_tab_session_areas(b)), (1, 1));

    app.handle(IpcMessage::CloseTab { id: a.to_string() });
    assert_eq!(rustkit_engine::storage_tab_session_areas(a), 0, "the closed tab's sessionStorage is gone");
    assert_eq!(text(&content, "String(sessionStorage.getItem('s'))"), "tab b", "the open tab keeps its own");
}

/// #1839 R1 (HOLD 6279160899): in inline mode (`HIWAVE_CONTENT_THREAD=0`) a
/// load holds the page, and a tab switch during it must still name the new
/// tab: dropped, the next tab read the previous tab's `sessionStorage`.
#[test]
fn an_inline_tab_switch_mid_load_still_names_the_new_tab() {
    let origin = server();
    let app = App::with_tabs(0);
    app.handle(IpcMessage::CreateTab { url: Some(format!("{origin}/a")) });
    let a = app.active().expect("tab a");
    app.handle(IpcMessage::CreateTab { url: Some(format!("{origin}/b")) });
    let b = app.active().expect("tab b");
    let content = RustKitView::headless(Bounds::new(0, 0, 800, 600));

    show(&app, &content, a, "/a");
    content.read_for_test("sessionStorage.setItem('s', 'tab a'); 0");
    // Tab a starts a slow load of its own; the person switches to tab b
    // while it is still going.
    content.wry_load_url(&format!("{origin}/slow")).expect("load");
    assert!(content.step_load(), "tab a's load is still in progress");
    show(&app, &content, b, "/b");
    assert_eq!(read(&content), "null|null", "tab b has its own sessionStorage");
}
