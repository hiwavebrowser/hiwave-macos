//! WINDOW-STOP-CANCELS-SCRIPT-NAV: `window.stop()` was a no-op stub, so a page that asks to
//! leave and then stops (a bot-check, a redirect guard, a "stop the spinner" script) left anyway.
//! Expected values: Chrome for Testing 148.0.7778.216 with a local server (2026-12-09, the
//! capture is in the PR). In Chrome `location.href = x; window.stop()` leaves the page where it is
//! (the request may go out, nothing commits), `form.submit(); window.stop()` sends no request at
//! all, a `stop()` before the `location.href` does not persist, the script goes on running after
//! it, markup after the stopping script is never parsed, and an image an earlier script added is
//! cancelled (no request, `error` fires).
//!
//! Run by the engine headless lib suite (`window_stop` filter).

use super::*;
use crate::script_net_tests::serve_routes;

/// Loads `page` from a local server and returns where the page asked to go, the text of `#r`
/// afterwards, whether `#late` exists, and how long the load took.
fn run(page: &str) -> (Option<String>, String, bool, std::time::Duration) {
    let server = serve_routes(vec![("/", "text/html", page.to_string())]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 200, height: 100 }).expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let started = std::time::Instant::now();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    let took = started.elapsed();
    let asked = engine.take_script_navigation(view);
    let text = engine
        .execute_script(view, "document.getElementById('r') ? document.getElementById('r').textContent : 'none'")
        .unwrap();
    let text = text.trim_start_matches("String(\"").trim_end_matches("\")").to_string();
    let late = engine.execute_script(view, "String(!!document.getElementById('late'))").unwrap().contains("true");
    (asked, text, late, took)
}

#[test]
fn location_then_stop_does_not_navigate() {
    let (asked, ..) = run("<p id=r>A1</p><script>location.href='/next'; window.stop();</script>");
    assert_eq!(asked, None, "Chrome 148 stays on the page");
}

#[test]
fn two_assignments_then_stop_do_not_navigate() {
    let (asked, ..) = run("<p id=r>A8</p><script>location.href='/next'; location.href='/next2'; window.stop();</script>");
    assert_eq!(asked, None);
}

#[test]
fn a_get_form_submitted_then_stop_does_not_navigate() {
    let (asked, ..) = run(
        "<p id=r>A2</p><form id=f action=/next><input name=q value=1></form>\
<script>document.getElementById('f').submit(); window.stop();</script>",
    );
    assert_eq!(asked, None, "Chrome 148 sends no request at all");
}

/// A stop that came first is over: the navigation after it goes ahead.
#[test]
fn a_stop_before_the_navigation_does_not_persist() {
    let (asked, ..) = run("<p id=r>A4</p><script>window.stop(); location.href='/next';</script>");
    assert!(asked.as_deref().is_some_and(|u| u.ends_with("/next")), "{asked:?}");
}

#[test]
fn the_script_goes_on_after_stop() {
    let (_, text, ..) = run("<p id=r>A9</p><script>window.stop(); document.getElementById('r').textContent='AFTER'</script>");
    assert_eq!(text, "AFTER");
}

#[test]
fn markup_after_the_stopping_script_is_never_parsed() {
    let (_, _, late, _) = run("<p id=r>A11</p><script>window.stop();</script><p id=late>LATE</p>");
    assert!(!late, "Chrome 148 never parses what follows");
}

/// An image an earlier script added is cancelled by a later `stop()`: Chrome 148 sends no request for
/// it and fires `error`. (The image is 3 s away: wall clock with a wide margin, the healthy answer
/// is well under a second, the failure waits for the image.) Images in the markup are fetched
/// before the page's scripts run here, so a `stop()` cannot reach them: a named limit.
#[test]
fn an_image_added_by_an_earlier_script_is_cancelled() {
    let (_, text, _, took) = run(
        "<p id=r>A12</p><script>var i=new Image(); i.onload=function(){document.getElementById('r').textContent='LOADED'}; \
i.onerror=function(){document.getElementById('r').textContent='ERROR'}; i.src='/slow.png?delay=3000'; document.body.appendChild(i);</script>\
<script>window.stop();</script>",
    );
    assert!(took < std::time::Duration::from_millis(2000), "the load waited {took:?} for the image");
    // Chrome fires `error` on it; here the image is let go and hears nothing (a named limit).
    assert_ne!(text, "LOADED", "the cancelled image must not load");
}

/// Chrome 148 (a13): a `stop()` from a module script cuts nothing. The parser has finished by the
/// time a module (or `defer`, or `async`) script runs, so the body and what follows are in place.
#[test]
fn a_module_script_that_stops_leaves_the_document_alone() {
    let (_, text, late, _) = run(
        "<html><head><script type=module>window.stop();</script></head><body><p id=r>A13</p><p id=late>LATE</p></body></html>",
    );
    assert_eq!(text, "A13", "the body must survive a stop() from a module script");
    assert!(late, "what follows the module script is still there");
}

/// Chrome 148 (a16, a17): `stop()` cancels what is in flight when it is called. An image a timer
/// adds afterwards is fetched. (The route does not exist here: the request is the evidence.)
#[test]
fn an_image_added_after_the_stop_is_fetched() {
    let page = "<p id=r>A16</p><script>window.stop(); setTimeout(function(){var i=new Image(); \
i.src='/after.png'; document.body.appendChild(i);}, 50);</script>";
    let server = serve_routes(vec![("/", "text/html", page.to_string())]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 200, height: 100 }).expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    // The timer and the image it adds may come after the load returns: give the live loop turns.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while server.served("/after.png").is_empty() && std::time::Instant::now() < deadline {
        rt.block_on(async { tokio::time::sleep(std::time::Duration::from_millis(50)).await });
        let _ = engine.execute_script(view, "0");
    }
    assert!(!server.served("/after.png").is_empty(), "Chrome 148 fetches an image added after stop()");
}

/// Chrome 148: the same for a `defer` script, which runs after the parser has finished.
#[test]
fn a_deferred_script_that_stops_leaves_the_document_alone() {
    let page = "<html><head><script defer src=/d.js></script></head><body><p id=r>A13D</p><p id=late>LATE</p></body></html>";
    let server = serve_routes(vec![
        ("/", "text/html", page.to_string()),
        ("/d.js", "text/javascript", "window.stop();".to_string()),
    ]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 200, height: 100 }).expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    let late = engine.execute_script(view, "String(!!document.getElementById('late'))").unwrap();
    assert!(late.contains("true"), "the body survives a stop() from a deferred script: {late}");
}
