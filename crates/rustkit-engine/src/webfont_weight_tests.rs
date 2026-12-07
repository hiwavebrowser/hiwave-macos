//! WEBFONT-WEIGHT-FIRST-LOADED: which `@font-face` a web-font run draws.
//!
//! One family `T` with three faces, each a different installed font file so
//! the face shows in the width: 300 is Courier New, 500 Georgia, 700 Arial
//! Bold; text at 300, 400, 450, 600 and 700, `font-family: T, serif`.
//! Chrome for Testing 148 (span widths at 24px, served from a local server):
//!
//! - every file loaded: CSS font matching over the DECLARED faces, so 400
//!   and 450 draw the 500 face (css-fonts-4 §5.2: 400..500 look upward to
//!   500 first) and 600 draws 700 (above 500, upward first). RustKit took
//!   the nearest weight by distance: 400 drew 300 (a tie went to the first),
//!   600 drew 500.
//! - the 500 file still loading (sampled at 1.5 s, the file arrives at 9 s):
//!   400 and 450 draw the FALLBACK family (Times) until it arrives, then
//!   swap; they never draw another weight of `T`. RustKit matched over the
//!   faces that had loaded, so 400 and 450 drew the 300 face: whatever
//!   arrived decided the weight (shopify's Noto Sans JP, a different face
//!   per replay). Here the 500 file misses the subresource budget, as a
//!   still-loading face at the capture.
//! - the 500 file arriving at 6 s, sampled at 8 s (Chrome, per
//!   `font-display`): `swap` and `auto` swap it in when it arrives (400 and
//!   450 go from Times to the 500 face); `fallback` swaps it in at 2.5 s but
//!   not at 6 s (its swap period is 3 s); `optional` never does. RustKit
//!   dropped a face at the subresource budget for good, so a slow file left
//!   the fallback family drawn after it arrived.

use super::*;
use std::io::{Read, Write};

/// (id, Chrome width with every file loaded, Chrome width with 500 late).
const SPANS: &[(&str, f32, f32)] = &[
    ("w300", 216.047, 216.047),
    ("w400", 186.234, 167.547),
    ("w450", 186.234, 167.547),
    ("w600", 197.359, 197.359),
    ("w700", 197.359, 197.359),
];

const PAGE: &str = r#"<!doctype html><meta charset=utf-8>
<style>
@font-face{font-family:T;src:url(/t300.ttf);font-weight:300;font-display:DISPLAY}
@font-face{font-family:T;src:url(/t500.ttf);font-weight:500;font-display:DISPLAY}
@font-face{font-family:T;src:url(/t700.ttf);font-weight:700;font-display:DISPLAY}
body{margin:0;font-family:T,serif;font-size:24px}
span{white-space:pre}
</style>
<div><span id=w300 style="font-weight:300">Hamburgefonstiv</span></div>
<div><span id=w400 style="font-weight:400">Hamburgefonstiv</span></div>
<div><span id=w450 style="font-weight:450">Hamburgefonstiv</span></div>
<div><span id=w600 style="font-weight:600">Hamburgefonstiv</span></div>
<div><span id=w700 style="font-weight:700">Hamburgefonstiv</span></div>
"#;

/// Serve the page (every face with `font-display: display`) and the three
/// font files; `late_500_ms` delays the 500 face's answer. Also returns when
/// the page was requested: the test's loads queue behind each other, so the
/// clock the delays run on starts there.
fn serve(late_500_ms: u64, display: &str) -> (u16, std::sync::Arc<std::sync::Mutex<Option<std::time::Instant>>>) {
    let page_requested = std::sync::Arc::new(std::sync::Mutex::new(None));
    let requested = page_requested.clone();
    let fonts = "/System/Library/Fonts/Supplemental";
    let read = |name: &str| std::fs::read(format!("{fonts}/{name}")).expect("installed font");
    let routes: std::sync::Arc<Vec<(&'static str, &'static str, Vec<u8>, u64)>> = std::sync::Arc::new(vec![
        ("/", "text/html", PAGE.replace("DISPLAY", display).into_bytes(), 0),
        ("/t300.ttf", "font/ttf", read("Courier New.ttf"), 0),
        ("/t500.ttf", "font/ttf", read("Georgia.ttf"), late_500_ms),
        ("/t700.ttf", "font/ttf", read("Arial Bold.ttf"), 0),
    ]);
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

/// Load the page with the 500 file `late_500_ms` late under a 1.5 s
/// subresource budget; each span's width.
fn widths(late_500_ms: u64) -> Vec<f32> {
    widths_at(late_500_ms, "swap", 0)
}

/// [`widths`] for faces with `font-display: display`, read once the page
/// has turned its live loop (real time) until `sample_ms` after the page
/// was requested (0: right after the load).
fn widths_at(late_500_ms: u64, display: &str, sample_ms: u64) -> Vec<f32> {
    let (port, page_requested) = serve(late_500_ms, display);
    let config = EngineConfig { subresource_budget_ms: 1_500, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds::new(0, 0, 800, 400)).expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    let started = page_requested.lock().unwrap().expect("the page was requested");
    let sample = std::time::Duration::from_millis(sample_ms);
    let mut turned = std::time::Instant::now();
    while started.elapsed() < sample {
        std::thread::sleep(std::time::Duration::from_millis(50));
        let elapsed = turned.elapsed().as_millis() as u64;
        turned = std::time::Instant::now();
        rt.block_on(engine.pump_live_real(view, elapsed));
    }
    engine.render_view(view).expect("render");
    SPANS
        .iter()
        .map(|(id, _, _)| {
            let got = engine
                .execute_script(view, &format!("String(document.getElementById('{id}').getBoundingClientRect().width)"))
                .expect("script");
            let got = got.trim_start_matches("String(\"").trim_end_matches("\")");
            got.parse().unwrap_or(f32::NAN)
        })
        .collect()
}

fn check(case: &str, got: &[f32], want: impl Fn(&(&str, f32, f32)) -> f32) {
    let wrong: Vec<String> = SPANS
        .iter()
        .zip(got)
        .filter(|(span, got)| (**got - want(span)).abs() > 0.05)
        .map(|(span, got)| format!("{} ({case}): {got:.3}, Chrome {:.3}", span.0, want(span)))
        .collect();
    assert!(wrong.is_empty(), "web-font faces off Chrome's:\n{}", wrong.join("\n"));
}

#[test]
fn a_web_font_weight_is_matched_over_the_declared_faces() {
    check("every file loaded", &widths(0), |s| s.1);
}

#[test]
fn a_web_font_face_still_loading_draws_the_fallback_not_another_weight() {
    check("500 file late", &widths(4_000), |s| s.2);
}

#[test]
fn a_swap_face_that_arrives_after_the_budget_is_swapped_in() {
    check("swap, 500 file at 6 s, sampled at 8 s", &widths_at(6_000, "swap", 8_000), |s| s.1);
}

#[test]
fn an_auto_face_that_arrives_after_the_budget_is_swapped_in() {
    check("auto, 500 file at 6 s, sampled at 8 s", &widths_at(6_000, "auto", 8_000), |s| s.1);
}

#[test]
fn a_fallback_face_is_swapped_in_only_inside_its_3_s_swap_period() {
    check("fallback, 500 file at 2.5 s, sampled at 4 s", &widths_at(2_500, "fallback", 4_000), |s| s.1);
    check("fallback, 500 file at 6 s, sampled at 8 s", &widths_at(6_000, "fallback", 8_000), |s| s.2);
}

#[test]
fn an_optional_face_that_misses_the_budget_is_never_swapped_in() {
    check("optional, 500 file at 6 s, sampled at 8 s", &widths_at(6_000, "optional", 8_000), |s| s.2);
}
