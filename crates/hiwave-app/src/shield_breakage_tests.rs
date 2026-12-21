//! The breakage detector on a real page: a headless RustKit content view loads a local page, the
//! test stands in for the shield's block count (a headless view has no shield), and the page's own
//! script changes stand in for an anti-adblock script or a single-page app. The view's probe reads
//! the page as the live app's does.

use std::time::{Duration, Instant};

use rustkit_viewhost::Bounds;

use crate::shield_breakage::Signal;
use crate::webview_rustkit::RustKitView;

/// Serves `body` as HTML at every path.
fn server(body: &'static str) -> String {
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
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
            });
        }
    });
    format!("http://127.0.0.1:{port}/page")
}

const ARTICLE: &str = "<!doctype html><html><head><title>news</title></head><body>\
<main><h1>Story</h1><p>a</p><p>b</p><p>c</p><p>d</p><p>e</p><p>f</p><p>g</p><p>h</p><p>i</p><p>j</p>\
<ul><li>1</li><li>2</li><li>3</li><li>4</li><li>5</li><li>6</li><li>7</li><li>8</li></ul></main></body></html>";

/// A flag-off content view (the default path) on `url`, loaded, with a block count the test owns.
fn loaded(url: &str) -> (RustKitView, std::sync::Arc<hiwave_shield_intercept::PageWatch>) {
    let mut view = RustKitView::headless(Bounds::new(0, 0, 400, 300));
    let watch = view.watch_shield_for_test();
    view.wry_load_url(url).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while view.step_load() {
        assert!(Instant::now() < deadline, "the page did not load");
    }
    (view, watch)
}

/// The detector's turns over `secs` seconds of test clock from `start`, one every 100 ms: the
/// signals it gave.
fn turns(view: &RustKitView, start: Instant, from_ms: u64, to_ms: u64) -> Vec<Signal> {
    (from_ms..=to_ms)
        .step_by(100)
        .filter_map(|ms| view.breakage_signal(start + Duration::from_millis(ms)))
        .collect()
}

fn block(watch: &hiwave_shield_intercept::PageWatch) {
    watch.blocked.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// What an anti-adblock script does once its recovery requests are blocked: `document.body.remove()`.
#[test]
fn a_page_that_removes_its_body_after_a_blocked_request_fires_the_signal() {
    let (view, watch) = loaded(&server(ARTICLE));
    let t = Instant::now();
    block(&watch);
    assert_eq!(turns(&view, t, 0, 1000), vec![], "the page is whole");
    view.execute_script_sync("document.body.remove(); 1").expect("the page's script");
    assert_eq!(turns(&view, t, 1100, 3000), vec![Signal::ContentRemoved]);
    assert_eq!(turns(&view, t, 3100, 6000), vec![], "once per page");
}

/// A single-page app clears its tree and renders the next view after `history.pushState`.
#[test]
fn an_spa_that_clears_and_re_renders_after_push_state_does_not_fire() {
    let (view, watch) = loaded(&server(ARTICLE));
    let t = Instant::now();
    block(&watch);
    assert_eq!(turns(&view, t, 0, 1000), vec![]);
    view.execute_script_sync(
        "history.pushState({}, '', '/next'); var m = document.querySelector('main'); m.textContent = ''; 1",
    )
    .expect("clear");
    assert_eq!(turns(&view, t, 1100, 2000), vec![], "cleared after pushState");
    view.execute_script_sync("var m = document.querySelector('main'); for (var i = 0; i < 30; i++) m.appendChild(document.createElement('p')); 1")
        .expect("render");
    block(&watch);
    assert_eq!(turns(&view, t, 2100, 4000), vec![], "rendered again");
}

/// No block, nothing to suggest: an empty page losing its body says nothing, and is not probed.
#[test]
fn an_empty_page_with_no_blocks_does_not_fire() {
    let (view, _watch) = loaded(&server("<!doctype html><html><body></body></html>"));
    let t = Instant::now();
    assert_eq!(turns(&view, t, 0, 1000), vec![]);
    view.execute_script_sync("document.body.remove(); 1").expect("script");
    assert_eq!(turns(&view, t, 1100, 5000), vec![]);
}

/// An app that swaps its body out and back in place (no URL change): empty for one sample only.
#[test]
fn a_body_swapped_out_and_back_does_not_fire() {
    let (view, watch) = loaded(&server(ARTICLE));
    let t = Instant::now();
    block(&watch);
    assert_eq!(turns(&view, t, 0, 1000), vec![]);
    view.execute_script_sync("window.__b = document.body; window.__b.remove(); 1").expect("swap out");
    assert_eq!(turns(&view, t, 1100, 1700), vec![], "one sample without a body");
    view.execute_script_sync("document.documentElement.appendChild(window.__b); 1").expect("swap in");
    assert_eq!(turns(&view, t, 1800, 4000), vec![], "back");
}

/// A request to an anti-adblock beacon host is a signal once the shield blocked something on the
/// page; a site using that host for its own error reports, with nothing blocked, gets no notice.
#[test]
fn a_beacon_request_fires_the_signal_after_a_block() {
    let (view, watch) = loaded(&server(ARTICLE));
    let t = Instant::now();
    watch.beacons.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(turns(&view, t, 0, 500), vec![], "no block");
    block(&watch);
    assert_eq!(turns(&view, t, 600, 1000), vec![Signal::Beacon]);
}
