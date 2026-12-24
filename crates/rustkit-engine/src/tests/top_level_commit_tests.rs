//! The view's interceptor hears of a new top-level page (`InterceptHandler::top_level_committed`;
//! the shield's per-site exceptions key on it) only when the new document replaces the shown one.
//! A load that fails or is superseded after its response leaves the old page on screen, judged by
//! the old page's site.

use super::*;
use std::io::{Read, Write};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Sets the load phase hook for the life of the guard.
struct PhaseHook;

impl PhaseHook {
    fn set(hook: impl FnMut(&str) + 'static) -> Self {
        nav_cancel::LOAD_PHASE_HOOK.with(|h| *h.borrow_mut() = Some(Box::new(hook)));
        PhaseHook
    }
}

impl Drop for PhaseHook {
    fn drop(&mut self) {
        nav_cancel::LOAD_PHASE_HOOK.with(|h| *h.borrow_mut() = None);
    }
}

/// Records every top-level commit the engine reports.
#[derive(Default)]
struct Commits(Mutex<Vec<String>>);

impl rustkit_net::InterceptHandler for Commits {
    fn intercept(&self, _request: &rustkit_net::Request) -> rustkit_net::InterceptAction {
        rustkit_net::InterceptAction::Allow
    }
    fn top_level_committed(&self, url: &Url) {
        self.0.lock().unwrap().push(url.path().to_string());
    }
}

/// `/landed`: a page. `/empty404`: a 404 with no body. `/truncated`: a 200 that promises more
/// body than it sends. `/slow`: a 200 whose body is held until the test lets it go; the server
/// says when its headers are out.
fn server() -> (u16, mpsc::Receiver<()>, mpsc::Sender<()>) {
    let listener = crate::test_server::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (headers_tx, headers_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Arc::new(Mutex::new(release_rx));
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let headers_tx = headers_tx.clone();
            let release_rx = release_rx.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                let page = "<html><body><p>landed</p></body></html>";
                match path.as_str() {
                    "/empty404" => {
                        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    }
                    "/truncated" => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 5000\r\nConnection: close\r\n\r\n<html><body>",
                        );
                    }
                    "/slow" => {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            page.len()
                        );
                        let _ = stream.flush();
                        let _ = headers_tx.send(());
                        let _ = release_rx.lock().unwrap().recv_timeout(Duration::from_secs(10));
                        let _ = stream.write_all(page.as_bytes());
                    }
                    _ => {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
                            page.len()
                        );
                    }
                }
            });
        }
    });
    (port, headers_rx, release_tx)
}

fn engine_with_commits() -> (Engine, EngineViewId, Arc<Commits>) {
    let commits = Arc::new(Commits::default());
    let mut interceptor = rustkit_net::RequestInterceptor::new();
    interceptor.add_handler(commits.clone());
    let mut engine = Engine::with_interceptor(EngineConfig::default(), Some(interceptor)).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 200, height: 100 }).expect("view");
    (engine, view, commits)
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

fn at(port: u16, path: &str) -> Url {
    Url::parse(&format!("http://127.0.0.1:{port}{path}")).unwrap()
}

#[test]
fn an_empty_error_response_keeps_the_shown_pages_site() {
    let (port, _headers, _release) = server();
    let (mut engine, view, commits) = engine_with_commits();
    let rt = runtime();
    rt.block_on(engine.load_url(view, at(port, "/landed"))).expect("landed");
    assert!(rt.block_on(engine.load_url(view, at(port, "/empty404"))).is_err(), "an empty 404 fails the load");
    assert_eq!(*commits.0.lock().unwrap(), vec!["/landed".to_string()]);
}

/// A body cut short. Today the fetch reads a document's whole body before it returns, so this fails
/// before the response is handled at all; kept so a streamed body cannot regress it.
#[test]
fn a_body_that_cannot_be_read_keeps_the_shown_pages_site() {
    let (port, _headers, _release) = server();
    let (mut engine, view, commits) = engine_with_commits();
    let rt = runtime();
    rt.block_on(engine.load_url(view, at(port, "/landed"))).expect("landed");
    assert!(rt.block_on(engine.load_url(view, at(port, "/truncated"))).is_err(), "a cut-off body fails the load");
    assert_eq!(*commits.0.lock().unwrap(), vec!["/landed".to_string()]);
}

/// Cancelled after the response and the parse, before the document is stored (the `parse` load
/// phase sits between the two): the old page stays on screen.
#[test]
fn a_load_cancelled_after_its_response_keeps_the_shown_pages_site() {
    let (port, _headers, _release) = server();
    let (mut engine, view, commits) = engine_with_commits();
    let rt = runtime();
    rt.block_on(engine.load_url(view, at(port, "/landed"))).expect("landed");
    let canceller = engine.nav_canceller(view).unwrap();
    let _hook = PhaseHook::set(move |phase| {
        if phase == "parse" {
            assert!(canceller.cancel_current(), "the load was in progress");
        }
    });
    rt.block_on(engine.load_url(view, at(port, "/next"))).expect("a cancelled load is not an error");
    assert_eq!(*commits.0.lock().unwrap(), vec!["/landed".to_string()]);
}

/// The other side: a page that does replace the shown one is reported once, after its redirects.
#[test]
fn a_page_that_replaces_the_shown_one_is_reported() {
    let (port, _headers, _release) = server();
    let (mut engine, view, commits) = engine_with_commits();
    let rt = runtime();
    rt.block_on(engine.load_url(view, at(port, "/landed"))).expect("landed");
    rt.block_on(engine.load_url(view, at(port, "/next"))).expect("next");
    assert_eq!(*commits.0.lock().unwrap(), vec!["/landed".to_string(), "/next".to_string()]);
}
