//! An https page whose markup and script name http: URLs, loaded whole: what goes out, and what the page hears.
//! Chrome for Testing 148.0.7778.216: docs/diagnostics/2026-12-21/mixed_content_cft148.json (`kinds`, `events`);
//! `rustkit_net::mixed_content`'s tests run all of it.
//!
//! The page is served by a stand-in replay proxy, as `script_crossorigin_mode_tests` does.
//! Runs in the engine headless lib suite (gate stage 1).

use super::*;
use std::io::{Read, Write};
use crate::test_server::TcpListener;
use std::sync::{Arc, Mutex};

const PAGE: &str = "https://page.test/";
const SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'><rect width='4' height='4'/></svg>";

fn serve(page: &'static str, asked: Arc<Mutex<Vec<String>>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let asked = asked.clone();
            std::thread::spawn(move || {
                let mut head = Vec::new();
                let mut buf = [0u8; 4096];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&head).to_string();
                let url = head
                    .lines()
                    .filter_map(|line| line.split_once(':'))
                    .find(|(name, _)| name.eq_ignore_ascii_case("x-original-url"))
                    .map(|(_, value)| value.trim().to_string())
                    .unwrap_or_default();
                let (kind, body) = match url.rsplit('.').next() {
                    _ if url == PAGE => ("text/html", page.to_string()),
                    Some("js") => ("text/javascript", format!("log.push('ran {url}')")),
                    Some("css") => ("text/css", "body{color:rgb(1, 2, 3)}".to_string()),
                    Some("svg") => ("image/svg+xml", SVG.to_string()),
                    _ => ("text/plain", "x".to_string()),
                };
                if url != PAGE {
                    asked.lock().unwrap().push(url);
                }
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            });
        }
    });
    port
}

/// What the page asked for, sorted, and its `log`, sorted.
fn load(page: &'static str) -> (Vec<String>, String) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let port = serve(page, asked.clone());
    let config = EngineConfig { replay_proxy: Some(Url::parse(&format!("http://127.0.0.1:{port}")).unwrap()), ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, Url::parse(PAGE).unwrap())).expect("loads");
    for _ in 0..25 {
        rt.block_on(engine.pump_live(view, 25));
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let log = engine.execute_script(view, "log.slice().sort().join('; ')").expect("log");
    let mut asked = asked.lock().unwrap().clone();
    asked.sort();
    (asked, log)
}

#[test]
fn an_https_page_runs_no_http_script_and_applies_no_http_sheet() {
    let (asked, log) = load(
        r#"<!doctype html><head><script>var log = [];
        addEventListener('error', function (e) { if (e.target.id) log.push('error ' + e.target.id); }, true);
        addEventListener('load', function (e) { if (e.target.id) log.push('load ' + e.target.id); }, true);</script>
        <link rel=stylesheet id=sheet href="http://a.test/c.css"><link rel=stylesheet id=safe href="https://a.test/c2.css">
        <script id=classic src="http://a.test/s.js"></script><script id=late defer src="http://a.test/d.js"></script>
        <script id=module type=module src="http://a.test/m.js"></script><script src="https://a.test/safe.js"></script></head>
        <body><script>
        var s = document.createElement('script'); s.id = 'made'; s.src = 'http://a.test/made.js'; document.head.append(s);
        var l = document.createElement('link'); l.id = 'madesheet'; l.rel = 'stylesheet'; l.href = 'http://a.test/made.css'; document.head.append(l);
        fetch('http://a.test/f').catch(function (e) { log.push('fetch ' + e.name); });</script></body>"#,
    );
    assert_eq!(asked, ["https://a.test/c2.css", "https://a.test/safe.js"], "log: {log}");
    for heard in ["error made;", "error madesheet;", "error module;", "error sheet;", "fetch TypeError", "ran https://a.test/safe.js"] {
        assert!(log.contains(heard), "{heard} is not in {log}");
    }
    assert_eq!(log.matches("ran ").count(), 1, "{log}");
}

#[test]
fn an_http_image_is_asked_for_over_https_only() {
    let (asked, log) = load(
        r#"<!doctype html><body><script>var log = [];</script>
        <img src="http://a.test/i.svg" onload="log.push('load ' + this.src)" onerror="log.push('error')">
        <img srcset="http://a.test/set.svg 1x" onerror="log.push('set refused')"><picture><source srcset="http://a.test/picture.svg"><img></picture>
        <img srcset="http://a.test/both.svg 1x"><div style="width:9px;height:9px;background:url(http://a.test/both.svg)"></div>
        <div style="width:9px;height:9px;background:url(http://a.test/b.svg)"></div></body>"#,
    );
    // `both.svg` is asked for as the background it also is.
    assert_eq!(asked, ["https://a.test/b.svg", "https://a.test/both.svg", "https://a.test/i.svg"], "log: {log}");
    assert!(log.contains("load http://a.test/i.svg") && log.contains("set refused"), "{log}");
}
