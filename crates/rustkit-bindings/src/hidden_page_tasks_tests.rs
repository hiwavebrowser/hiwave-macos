//! VT2 (R1 on #2128): a hidden, silent page wakes its timers once a second, but the events the
//! platform queues as tasks are not timers and arrive at once, as a `MessageChannel` message
//! does (Chrome 148, `docs/diagnostics/2026-12-21/hidden_tab_cft148.json`, "mc"/"pm"): MSE's
//! `sourceopen`, `history.back()`'s `popstate`, a text track list's `addtrack`, and a worker's
//! load `error`. Run by `cargo test -p rustkit-bindings --lib` (crate suite).

use super::*;

/// A hidden page on `setup`, past the turn that opened this second's wake.
fn hidden_page(setup: &str) -> DomBindings {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(Document::parse_html("<!doctype html><video></video>").unwrap())).unwrap();
    b.set_location(&Url::parse("https://site.test/").unwrap()).unwrap();
    b.evaluate("var heard = [];").unwrap();
    b.evaluate(setup).unwrap();
    b.set_page_hidden(true, false).unwrap();
    b.advance_timers_for_frame(16, 1_000, 0).unwrap();
    b
}

/// What the page heard by the end of the next turn, `trigger` run before it (with the host
/// object when `host`). A zero timer set beside it says the page's timers are held.
fn heard(b: &DomBindings, trigger: &str, host: bool) -> String {
    b.evaluate("setTimeout(function () { heard.push('timer'); }, 0);").unwrap();
    if host {
        b.runtime.borrow_mut().evaluate_with_host(trigger).unwrap();
    } else {
        b.evaluate(trigger).unwrap();
    }
    for _ in 0..3 {
        b.advance_timers_for_frame(16, 1_000, 0).unwrap();
    }
    match b.evaluate("heard.join(',')").unwrap() {
        JsValue::String(s) => s,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_hidden_page_hears_mse_sourceopen_at_once() {
    let b = hidden_page("var ms = new MediaSource(); ms.addEventListener('sourceopen', function () { heard.push('sourceopen'); });");
    assert_eq!(heard(&b, "__rk.mseOpen(ms);", true), "sourceopen");
}

#[test]
fn a_hidden_page_hears_popstate_at_once() {
    let b = hidden_page("history.pushState(1, '', '/two'); addEventListener('popstate', function () { heard.push('popstate'); });");
    assert_eq!(heard(&b, "history.back();", false), "popstate");
}

#[test]
fn a_hidden_page_hears_a_new_text_track_at_once() {
    let b = hidden_page(
        "var v = document.querySelector('video'); v.textTracks.addEventListener('addtrack', function () { heard.push('addtrack'); });",
    );
    assert_eq!(heard(&b, "v.addTextTrack('subtitles');", false), "addtrack");
}

#[test]
fn a_hidden_page_hears_its_worker_fail_at_once() {
    let b = hidden_page("");
    assert_eq!(heard(&b, "var w = new Worker('data:x'); w.onerror = function () { heard.push('error'); };", false), "error");
}
