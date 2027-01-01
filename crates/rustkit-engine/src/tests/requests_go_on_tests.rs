//! Requests of one page do not wait for another's script: two tabs that share the connections, as the
//! app's do. The client's own tests are `rustkit-http`'s `network_tests`.

use std::io::{BufRead, BufReader, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rustkit_viewhost::Bounds;
use tokio::sync::oneshot::error::TryRecvError;
use url::Url;

use crate::content_thread::ContentThread;
use crate::{EngineBuilder, EngineConfig, LoadState, PageEvent};

const LONG: Duration = Duration::from_secs(20);

/// A server that keeps its connections open, and what it was asked and when a client left: `/a`, `left /a`.
fn server() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = crate::test_server::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let noted = seen.clone();
    std::thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            let seen = noted.clone();
            std::thread::spawn(move || {
                let mut requests = BufReader::new(socket);
                while let Some(path) = request(&mut requests) {
                    seen.lock().unwrap().push(path.clone());
                    if path == "/never" {
                        let _ = request(&mut requests);
                        return seen.lock().unwrap().push("left /never".into());
                    }
                    let (kind, body) = match path.as_str() {
                        // Two scripts at once: the page's own thread opens a connection for one of them.
                        "/tab" => ("text/html", "<script src=/one.js></script><script src=/two.js></script>"),
                        "/one.js" | "/two.js" => ("text/javascript", "1"),
                        _ => ("text/plain", "ok"),
                    };
                    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nCache-Control: no-store\r\nContent-Length: {}\r\n\r\n", body.len());
                    if requests.get_mut().write_all(format!("{head}{body}").as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    (base, seen)
}

/// The path of the next request; `None` when the client has gone.
fn request(from: &mut impl BufRead) -> Option<String> {
    let (mut path, mut line) = (None, String::new());
    loop {
        line.clear();
        if from.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line.trim().is_empty() {
            return path;
        }
        path = path.or_else(|| line.split(' ').nth(1).map(str::to_string));
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = std::time::Instant::now() + LONG;
    while !done() {
        assert!(std::time::Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn tab(pool: &Arc<rustkit_net::ConnectionPool>, url: &str) -> ContentThread {
    let builder = EngineBuilder::new().with_config(EngineConfig::as_the_app()).connection_pool(Arc::clone(pool));
    let page = ContentThread::spawn(builder, Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("a page thread");
    open(&page, url);
    page
}

fn open(page: &ContentThread, url: &str) {
    let nav = page.navigate(Url::parse(url).unwrap());
    until("the load ends", || {
        page.poll().iter().any(|e| matches!(e, PageEvent::LoadState { state: LoadState::Complete, nav_id } if *nav_id == nav))
    });
}

fn eval(page: &ContentThread, script: &str) -> String {
    let (mut answer, mut got) = (page.eval(script), None);
    until("the page answers", || {
        page.poll();
        got = answer.try_recv().ok();
        got.is_some()
    });
    format!("{:?}", got.unwrap())
}

#[test]
fn a_tabs_requests_are_answered_while_another_tab_runs_a_script() {
    let (base, _) = server();
    let pool = Arc::new(rustkit_net::ConnectionPool::new());
    let (busy, other) = (tab(&pool, &format!("{base}/tab")), tab(&pool, &format!("{base}/tab")));
    let mut script = busy.eval("const end = performance.now() + 5000; while (performance.now() < end); 1");
    eval(&other, "globalThis.got = 0; for (let i = 0; i < 6; i++) fetch('/now?' + i).then((r) => r.text()).then(() => got++); 1");
    until("the requests are answered", || eval(&other, "'got ' + got").contains("got 6"));
    assert!(matches!(script.try_recv(), Err(TryRecvError::Empty)), "they waited for the other tab's script");
}

#[test]
fn a_page_that_is_left_ends_its_request_and_hears_nothing_of_it() {
    let (base, seen) = server();
    let pool = Arc::new(rustkit_net::ConnectionPool::new());
    let page = tab(&pool, &format!("{base}/tab"));
    eval(&page, "fetch('/never').then(() => localStorage.heard = 1, () => localStorage.heard = 2); 1");
    until("the request is out", || seen.lock().unwrap().iter().any(|s| s == "/never"));
    open(&page, &format!("{base}/next"));
    until("the connection is given up", || seen.lock().unwrap().iter().any(|s| s == "left /never"));
    assert!(eval(&page, "'heard ' + localStorage.heard").contains("heard undefined"));
}
