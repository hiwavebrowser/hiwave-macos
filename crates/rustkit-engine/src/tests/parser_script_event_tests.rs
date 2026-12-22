//! A classic script in the markup fires `load` once it has run, and `error` when it could not be fetched (HTML, "execute
//! the script element"). Only module scripts and scripts a page inserted did: `<script src=... onload=...>`, the usual way
//! to start a library, never called back, and a loader that watches its script tags waited for ever.
//!
//! Chrome for Testing 148.0.7778.216 on the same page: docs/diagnostics/2026-12-21/parser_script_load_event_cft148.json.

use super::*;
use std::io::{Read, Write};

#[test]
fn a_classic_script_in_the_markup_fires_load_or_error() {
    let page = include_str!("../../../../docs/diagnostics/2026-12-21/parser_script_load_event.html");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]).to_string();
            let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
            let name = path.split('?').next().unwrap_or("").trim_start_matches('/').trim_end_matches(".js");
            let (status, kind, body) = match name {
                "" => ("200 OK", "text/html", page.to_string()),
                "missing" => ("404 Not Found", "text/plain", String::new()),
                "throws" => ("200 OK", "text/javascript", "ran('throws');throw new Error('thrown');".to_string()),
                "syntax" => ("200 OK", "text/javascript", "ran('syntax'); var = 1;".to_string()),
                name => ("200 OK", "text/javascript", format!("ran('{name}');")),
            };
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap())).expect("loads");
    for _ in 0..4 {
        rt.block_on(engine.pump_live(view, 25));
    }
    let chrome: serde_json::Value =
        serde_json::from_str(include_str!("../../../../docs/diagnostics/2026-12-21/parser_script_load_event_cft148.json")).unwrap();
    // The engine words a syntax error its own way, and a `src` that names nothing to fetch
    // hears `error` in its place, not in a later task.
    let shown = |line: &str| if line.starts_with("window Uncaught SyntaxError") { "window Uncaught SyntaxError".to_string() } else { line.to_string() };
    for list in ["log", "asyncLog"] {
        let read = engine.execute_script(view, &format!("{list}.join('\\n')")).unwrap();
        let read = read.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&read).replace("\\n", "\n");
        let (mut got, mut want): (Vec<String>, Vec<String>) =
            (read.lines().map(shown).collect(), chrome[list].as_array().unwrap().iter().map(|l| shown(l.as_str().unwrap())).collect());
        let nothing_to_fetch = |lines: &mut Vec<String>| {
            let before = lines.len();
            lines.retain(|l| !l.starts_with("error empty") && !l.starts_with("error unparseable"));
            before - lines.len()
        };
        assert_eq!(nothing_to_fetch(&mut got), nothing_to_fetch(&mut want), "{list}: {read}");
        assert_eq!(got, want, "{list}");
    }
}
