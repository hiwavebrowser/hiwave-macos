//! What a page gets of another origin's images and web fonts, as Chrome for Testing 148.0.7778.216 does
//! (`docs/diagnostics/2026-12-21/resource_policy_cft148.json`): an image is kept back by its
//! `Cross-Origin-Resource-Policy`, a font by the CORS check.
//!
//! Two loopback origins cannot stand in for two (a loopback page reaches its own only), so a stand-in replay proxy
//! answers each URL by its `x-original-url`, as in `script_crossorigin_mode_tests`.

use super::*;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

const AHEM: &[u8] = include_bytes!("../../../rustkit-text/tests/fixtures/Ahem.ttf");
const PNG: &[u8] = include_bytes!("../../../../docs/diagnostics/2026-11-16/frame_canvas_shape.png");
const PAGE: &str = "https://a.test/";

const HTML: &str = r#"<!doctype html><style>
@font-face { font-family: Own; src: url(/own.ttf); }
@font-face { font-family: Bare; src: url(https://b.test/bare.ttf); }
@font-face { font-family: Allowed; src: url(https://b.test/allowed.ttf); }
p { font-family: Own, Bare, Allowed; }
</style><p>text</p><iframe></iframe><script>
window.got = {};
function ask(doc, name, url) {
  var img = doc.createElement('img');
  img.onload = function () { got[name] = 'load'; };
  img.onerror = function () { got[name] = 'error'; };
  img.src = url;
  doc.body.appendChild(img);
}
ask(document, 'own', '/refusing.png');
ask(document, 'other', 'https://b.test/refusing.png');
ask(document, 'open', 'https://b.test/open.png');
</script>"#;

/// Answers each URL; keeps the font requests' `Origin`.
fn serve(origins: Arc<Mutex<Vec<String>>>) -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut head = Vec::new();
            let mut buf = [0u8; 4096];
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => head.extend_from_slice(&buf[..n]),
                }
            }
            let head = String::from_utf8_lossy(&head).to_string();
            let header = |name: &str| {
                let line = head.lines().filter_map(|l| l.split_once(':')).find(|(n, _)| n.eq_ignore_ascii_case(name));
                line.map(|(_, v)| v.trim().to_string()).unwrap_or_default()
            };
            let url = header("x-original-url");
            let (kind, extra, body) = if url == PAGE {
                ("text/html", "", HTML.as_bytes())
            } else if url.contains(".ttf") {
                origins.lock().unwrap().push(format!("{url} {}", header("origin")));
                let allows = if url.contains("allowed") { "access-control-allow-origin: *\r\n" } else { "" };
                ("font/ttf", allows, AHEM)
            } else {
                let refuses = if url.contains("refusing") { "cross-origin-resource-policy: same-origin\r\n" } else { "" };
                ("image/png", refuses, PNG)
            };
            let head = format!("HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body);
        }
    });
    port
}

#[test]
fn a_page_gets_what_the_other_origin_lets_it_have() {
    let origins = Arc::new(Mutex::new(Vec::new()));
    let proxy = Url::parse(&format!("http://127.0.0.1:{}", serve(origins.clone()))).unwrap();
    let config =
        EngineConfig { replay_proxy: Some(proxy), nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, Url::parse(PAGE).unwrap())).expect("loads");
    let mut got = String::new();
    for _ in 0..200 {
        rt.block_on(engine.pump_live(view, 10));
        got = engine.execute_script(view, "Object.keys(got).sort().map(k => k + '=' + got[k]).join()").unwrap();
        if got.matches('=').count() == 3 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(got.contains("open=load,other=error,own=load"), "{got}");
    // What a blank frame loads is asked for with its page's origin.
    let frames: Vec<_> = engine.views[&view].frames.values().map(|frame| frame.view).collect();
    assert_eq!(frames.len(), 1, "the blank frame has a document");
    assert_eq!(engine.views[&frames[0]].url.as_ref().map(Url::scheme), Some("about"));
    assert_eq!(engine.origin_url(frames[0]).as_ref().map(Url::as_str), Some(PAGE));

    let loaded: Vec<_> = ["Own", "Bare", "Allowed"]
        .into_iter()
        .filter(|family| {
            let rule = engine.view_font_face_rules(view).into_iter().find(|rule| rule.family == *family).expect("the rule");
            let partition = Engine::font_partition(engine.views[&view].url.as_ref());
            let key = rustkit_layout::FontCacheKey::new(partition, &Engine::layout_font_face(&rule));
            engine.lctx.font_loader.is_loaded_key(&key)
        })
        .collect();
    assert_eq!(loaded, ["Own", "Allowed"]);
    let mut origins = origins.lock().unwrap().clone();
    origins.sort();
    assert_eq!(
        origins,
        ["https://a.test/own.ttf https://a.test", "https://b.test/allowed.ttf https://a.test", "https://b.test/bare.ttf https://a.test"]
    );
}
