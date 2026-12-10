//! `navigator.sendBeacon` reaches the network: a POST with its body, its
//! Content-Type and the page's cookies, as Chromium 143 sends it to a
//! loopback server (`POST /b2`, `content-type: text/plain;charset=UTF-8`,
//! `cookie: c=1`, body `hello`). It used to send nothing.
//!
//! A page engine (no presenter, no GPU surface), as the content thread
//! builds it.

use super::*;
use crate::script_net_tests::serve_routes;
use std::time::{Duration, Instant};

#[test]
fn a_beacon_is_posted_with_its_body_type_and_the_page_cookies() {
    let page = "<script>document.cookie = 'c=1; path=/'; \
                window.sent = navigator.sendBeacon('/ping?ei=1', 'hello');</script><p>page</p>";
    let server = serve_routes(vec![("/", "text/html", page.to_string())]);
    let mut engine = Engine::new_page(EngineConfig::default(), None, Arc::new(AtomicU64::new(0))).expect("engine");
    let id = engine.create_page_view(Bounds::new(0, 0, 800, 600)).expect("page view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(id, url)).expect("load_url");
    let deadline = Instant::now() + Duration::from_secs(10);
    while server.served("/ping?ei=1").is_empty() && Instant::now() < deadline {
        let _ = rt.block_on(engine.pump_live(id, 16));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(engine.execute_script(id, "String(window.sent)").unwrap(), "String(\"true\")");
    let served = server.served("/ping?ei=1");
    assert_eq!(served.len(), 1, "the beacon reached the server once");
    let head = served[0].head.to_ascii_lowercase();
    assert!(head.starts_with("post /ping?ei=1 "), "{head}");
    assert!(head.contains("\r\ncontent-type: text/plain;charset=utf-8\r\n"), "{head}");
    assert!(head.contains("\r\ncookie: c=1\r\n"), "{head}");
    assert!(head.contains("\r\ncontent-length: 5\r\n"), "{head}");
}
