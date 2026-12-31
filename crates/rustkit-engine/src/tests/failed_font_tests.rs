//! When a web font that failed is asked for again, against Chrome 148
//! (`tools/parity_oracle/failed_font_log.mjs`).

use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

const AHEM: &[u8] = include_bytes!("../../../rustkit-text/tests/fixtures/Ahem.ttf");
const CASES: &str = include_str!("../../../../tools/parity_oracle/failed_font_cases.json");

/// Pages at `/page/<name>/…`, each with the font `/<name>.ttf`. Its first two requests fail: a 404
/// for `missing`, a connection cut in the body for `cut`, a page of text for `nofont`. A page at
/// `…/framed` holds another in a frame.
fn serve() -> (u16, Arc<AtomicUsize>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fonts = Arc::new(AtomicUsize::new(0));
    let asked = fonts.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            let _ = reader.read_line(&mut first);
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let path = first.split(' ').nth(1).unwrap_or_default();
            let (status, kind, body, sent) = if let Some(name) = path.strip_prefix("/page/") {
                let frame = if name.ends_with("/framed") { "<iframe src=inner></iframe>" } else { "" };
                let name = name.split('/').next().unwrap_or_default();
                let page = format!(
                    "<!doctype html><style>@font-face {{ font-family: L; src: url(/{name}.ttf); }} \
                     span {{ font: 20px/20px L, monospace; }}</style><span id=a>XXXXX</span>{frame}"
                );
                ("200 OK", "text/html", page.into_bytes(), usize::MAX)
            } else if !path.ends_with(".ttf") {
                ("404 Not Found", "text/plain", Vec::new(), usize::MAX)
            } else {
                match (asked.fetch_add(1, Ordering::Relaxed), path) {
                    (0 | 1, "/missing.ttf") => ("404 Not Found", "text/plain", Vec::new(), usize::MAX),
                    (0 | 1, "/nofont.ttf") => ("200 OK", "text/html", b"<!doctype html><p>No such page".to_vec(), usize::MAX),
                    (0 | 1, _) => ("200 OK", "font/ttf", AHEM.to_vec(), 100),
                    _ => ("200 OK", "font/ttf", AHEM.to_vec(), usize::MAX),
                }
            };
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(&body[..sent.min(body.len())]);
        }
    });
    (port, fonts)
}

/// Each case and step: the requests for the font so far and whether the text is drawn in it, here
/// and in Chrome.
fn steps() -> Vec<(String, (u64, bool), (u64, bool))> {
    let recorded: serde_json::Value = serde_json::from_str(CASES).unwrap();
    let mut seen = Vec::new();
    for case in recorded["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let (port, fonts) = serve();
        // As the app runs: no load waits for a font.
        let config = EngineConfig { post_load_requests_live: true, nested_contexts: true, ..EngineConfig::default() };
        let mut engine = Engine::new(config).expect("engine");
        let tab = |engine: &mut Engine| engine.create_headless_view(Bounds { x: 0, y: 0, width: 600, height: 200 }).expect("view");
        let first = tab(&mut engine);
        let page = case["page"].as_str().unwrap_or(name);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for step in case["steps"].as_array().unwrap() {
            let what = step["what"].as_str().unwrap();
            let view = if what == "second tab" { tab(&mut engine) } else { first };
            if what == "sheet" {
                engine.execute_script(view, "var e = document.createElement('style'); e.textContent = '@font-face { font-family: N; src: url(/other); } b { color: red; }'; document.head.appendChild(e);").expect("script");
            } else if what == "edit" {
                engine.execute_script(view, "document.getElementById('a').textContent = 'XXXX'; document.body.offsetWidth; document.getElementById('a').textContent = 'XXXXX';").expect("script");
            } else {
                let next = if what == "next page" { "/next" } else { "" };
                let url = Url::parse(&format!("http://127.0.0.1:{port}/page/{page}{next}")).unwrap();
                rt.block_on(engine.load_url(view, url)).expect("load");
            }
            for _ in 0..40 {
                rt.block_on(engine.pump_live(view, 16));
                std::thread::sleep(std::time::Duration::from_millis(3));
            }
            let ahem = engine.execute_script(view, "document.getElementById('a').offsetWidth === 100").expect("read");
            let asked = fonts.load(Ordering::Relaxed) as u64;
            let chrome = (step["requests"].as_u64().unwrap(), step["ahem"].as_bool().unwrap());
            seen.push((format!("{name}, {what}"), (asked, ahem.contains("true")), chrome));
        }
    }
    seen
}

#[test]
fn a_font_that_failed_is_asked_for_once_per_document() {
    for (step, here, chrome) in steps() {
        assert_eq!(here.0, chrome.0, "{step}");
    }
}

#[test]
fn a_font_that_failed_is_drawn_when_it_comes() {
    for (step, here, chrome) in steps() {
        assert_eq!(here.1, chrome.1, "{step}");
    }
}
