//! LATE-SHEET-FONTFACE-FETCH: an `@font-face` that a document declares
//! after the load's font phase still has its file fetched.
//!
//! The family `T` (Georgia's file) is declared only in a sheet that comes
//! late; the text is `font-family: T, serif`. Chrome for Testing 148, span
//! width at 24px read at 5 s from a local server:
//!
//! - a linked sheet that misses the subresource budget (it answers at
//!   2.5 s): Times (167.547) until it lands, then T (186.234);
//! - a `<link rel=stylesheet>` a script inserts at 200 ms: the same;
//! - a `<style>` with the rule that a script inserts at 200 ms: T.
//!
//! RustKit fetched remote faces only in the load's font phase, so a face
//! declared after it was never fetched and Times stayed drawn. On the board,
//! youtube's script-inserted fonts.googleapis.com sheets (Roboto italics,
//! Roboto Mono, 42 faces) and x's late `use-jetfuel-strings` sheet (7
//! TwitterChirp faces) were never fetched.

use super::*;
use std::io::{Read, Write};

const T_WIDTH: f32 = 186.234;

const BODY: &str = "<style>body{margin:0;font-size:24px}span{white-space:pre;font-family:T,serif}</style>\
<span id=s>Hamburgefonstiv</span>";

const SHEET: &str = "@font-face{font-family:T;src:url(/t.ttf);font-display:swap}";

fn page(case: &str) -> String {
    let head = "<!doctype html><meta charset=utf-8>";
    match case {
        "late-link" => format!("{head}<link rel=stylesheet href=/late.css>{BODY}"),
        "inserted-link" => format!(
            "{head}{BODY}<script>setTimeout(function(){{var l=document.createElement('link');\
             l.rel='stylesheet';l.href='/late.css';document.head.appendChild(l)}},200)</script>"
        ),
        "inserted-style" => format!(
            "{head}{BODY}<script>setTimeout(function(){{var s=document.createElement('style');\
             s.textContent='{SHEET}';document.head.appendChild(s)}},200)</script>"
        ),
        _ => unreachable!(),
    }
}

/// Serve `page`, the sheet (answering after `sheet_ms`) and the font file;
/// also returns when the page was requested, which the sample time counts
/// from (the suite's loads queue behind each other).
fn serve(page: String, sheet_ms: u64) -> (u16, std::sync::Arc<std::sync::Mutex<Option<std::time::Instant>>>) {
    let font = std::fs::read("/System/Library/Fonts/Supplemental/Georgia.ttf").expect("installed font");
    let routes: std::sync::Arc<Vec<(&'static str, &'static str, Vec<u8>, u64)>> = std::sync::Arc::new(vec![
        ("/", "text/html", page.into_bytes(), 0),
        ("/late.css", "text/css", SHEET.as_bytes().to_vec(), sheet_ms),
        ("/t.ttf", "font/ttf", font, 0),
    ]);
    let page_requested = std::sync::Arc::new(std::sync::Mutex::new(None));
    let requested = page_requested.clone();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let routes = routes.clone();
            let requested = requested.clone();
            std::thread::spawn(move || {
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let request = String::from_utf8_lossy(&request).to_string();
                let path = request.split_whitespace().nth(1).unwrap_or("/");
                if path == "/" {
                    requested.lock().unwrap().get_or_insert_with(std::time::Instant::now);
                }
                let Some((_, ctype, body, delay)) = routes.iter().find(|r| r.0 == path) else {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    return;
                };
                std::thread::sleep(std::time::Duration::from_millis(*delay));
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body);
            });
        }
    });
    (port, page_requested)
}

/// The span's width 5 s after the page was requested, the live loop turning
/// (real time) after a load under a 1.5 s subresource budget.
fn width_at_5_s(case: &str, sheet_ms: u64) -> f32 {
    let (port, page_requested) = serve(page(case), sheet_ms);
    let config = EngineConfig { subresource_budget_ms: 1_500, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds::new(0, 0, 800, 400)).expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    let started = page_requested.lock().unwrap().expect("the page was requested");
    let mut turned = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(5) {
        std::thread::sleep(std::time::Duration::from_millis(50));
        let elapsed = turned.elapsed().as_millis() as u64;
        turned = std::time::Instant::now();
        rt.block_on(engine.pump_live_real(view, elapsed));
    }
    engine.render_view(view).expect("render");
    let got = engine
        .execute_script(view, "String(document.getElementById('s').getBoundingClientRect().width)")
        .expect("script");
    got.trim_start_matches("String(\"").trim_end_matches("\")").parse().unwrap_or(f32::NAN)
}

fn check(case: &str, got: f32) {
    assert!((got - T_WIDTH).abs() <= 0.05, "{case}: {got:.3}, Chrome {T_WIDTH:.3} (T); Times is 167.547");
}

#[test]
fn a_face_in_a_sheet_that_missed_the_budget_is_fetched() {
    check("linked sheet at 2.5 s", width_at_5_s("late-link", 2_500));
}

#[test]
fn a_face_in_a_sheet_a_script_links_is_fetched() {
    check("script-inserted link", width_at_5_s("inserted-link", 0));
}

#[test]
fn a_face_in_a_style_a_script_inserts_is_fetched() {
    check("script-inserted style", width_at_5_s("inserted-style", 0));
}
