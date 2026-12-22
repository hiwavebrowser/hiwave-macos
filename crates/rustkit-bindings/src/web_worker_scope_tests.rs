//! What a dedicated worker's global scope has: the interfaces `testharness.js` and real worker scripts
//! ask for before they do anything, and the network through the page.

use super::web_worker_tests::{b64, bound, ev, pump_until};
use super::*;
use crate::net_bridge::{NetDelivery, NetRequest};
use std::collections::BTreeMap;

/// The same expressions, evaluated in a worker by Chrome 148 (tools/parity_oracle/worker_scope_log.mjs).
const CASES: &str = include_str!("../../../docs/diagnostics/2026-12-21/worker_scope_cases.json");
const CHROME: &str = include_str!("../../../docs/diagnostics/2026-12-21/worker_scope_cft148.json");

fn answer(b: &DomBindings, request: &NetRequest, content_type: &str, body: &str) {
    b.deliver_net_response(
        request.id,
        NetDelivery::Response {
            url: request.url.clone(),
            status: 200,
            status_text: "OK".into(),
            headers: vec![("content-type".into(), content_type.into())],
            body_b64: b64(body.as_bytes()),
            kind: "basic".into(),
            redirected: false,
        },
    )
    .unwrap();
}

/// A page whose worker `w` runs `script`; what it posts is in `got`.
fn worker(script: &str) -> DomBindings {
    let b = bound();
    b.evaluate("var got = [], errors = [], w = new Worker('http://a.test/dir/w.js'); w.onmessage = function (e) { got.push(e.data); }; w.onerror = function (e) { errors.push(e.message); };").unwrap();
    let asked = b.take_net_requests();
    answer(&b, &asked[0], "text/javascript", script);
    b
}

/// The next request the worker's script makes, once the page has relayed it.
fn relayed(b: &DomBindings) -> NetRequest {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        b.run_timers(0, 100).unwrap();
        if let Some(request) = b.take_net_requests().into_iter().next() {
            return request;
        }
        assert!(std::time::Instant::now() < end, "no request; {}", ev(b, "JSON.stringify([got, errors])"));
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

#[test]
fn the_scope_answers_as_chromes_does() {
    let cases: BTreeMap<String, String> = serde_json::from_str(CASES).unwrap();
    let chrome: BTreeMap<String, String> = serde_json::from_str(CHROME).unwrap();
    assert_eq!(cases.keys().collect::<Vec<_>>(), chrome.keys().collect::<Vec<_>>());
    let b = worker("onmessage = function (e) { var v; try { v = String((0, eval)('(' + e.data[1] + ')')); } catch (x) { v = 'threw ' + x.name + ': ' + x.message; } postMessage([e.data[0], v]); };");
    b.evaluate(&format!("var cases = {CASES}; Object.keys(cases).forEach(function (k) {{ w.postMessage([k, cases[k]]); }});")).unwrap();
    assert!(pump_until(&b, &format!("got.length === {}", cases.len())), "{}", ev(&b, "JSON.stringify([got, errors])"));
    let got: Vec<(String, String)> = serde_json::from_str(&ev(&b, "JSON.stringify(got)")).unwrap();
    let wrong: Vec<_> = got
        .iter()
        .filter(|(name, value)| value.replace("/dir/", "/") != chrome[name])
        .map(|(name, value)| format!("{name}: {value:?}, Chrome {:?}", chrome[name]))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The page's bridge carries a worker's fetch(): the page's policy sees it, with the worker's script as
/// the referrer, and the answer (binary body included) goes back to the worker.
#[test]
fn fetch_in_a_worker_goes_through_the_page() {
    let b = worker(
        "fetch('data?x=1', { method: 'POST', body: 'sent', headers: { 'X-A': 'b' } })\
           .then(function (r) { return r.text().then(function (t) { postMessage([r.status, r.url, r.type, r.headers.get('content-type'), t].join()); }); });",
    );
    let first = relayed(&b);
    assert_eq!((first.method.as_str(), first.url.as_str()), ("POST", "http://a.test/dir/data?x=1"));
    assert_eq!(first.destination, "fetch");
    assert_eq!(first.referrer.as_deref(), Some("http://a.test/dir/w.js"));
    assert!(first.headers.contains(&("x-a".into(), "b".into())), "{:?}", first.headers);
    answer(&b, &first, "text/plain", "h\u{e9}llo");
    assert!(pump_until(&b, "got.length === 1"), "{}", ev(&b, "JSON.stringify([got, errors])"));
    assert_eq!(ev(&b, "got[0]"), "200,http://a.test/dir/data?x=1,basic,text/plain,h\u{e9}llo");
}

#[test]
fn a_refused_request_is_a_type_error_in_the_worker() {
    let b = worker("fetch('gone').catch(function (e) { postMessage(e.name + ': ' + e.message); });");
    let request = relayed(&b);
    b.deliver_net_response(request.id, NetDelivery::Error("network error".into())).unwrap();
    assert!(pump_until(&b, "got.length === 1"));
    assert_eq!(ev(&b, "got[0]"), "TypeError: Failed to fetch");
}

#[test]
fn xmlhttprequest_works_in_a_worker_both_ways() {
    let b = worker(
        "var x = new XMLHttpRequest(); x.open('GET', 'a'); x.onload = function () {\
           var y = new XMLHttpRequest(); y.open('GET', 'b', false); y.send();\
           postMessage(x.responseText + ' ' + y.status + ' ' + y.responseText); };\
         x.send();",
    );
    let first = relayed(&b);
    assert_eq!((first.url.as_str(), first.destination.as_str()), ("http://a.test/dir/a", "xhr"));
    answer(&b, &first, "text/plain", "async");
    let second = relayed(&b);
    assert_eq!(second.url, "http://a.test/dir/b");
    answer(&b, &second, "text/plain", "sync");
    assert!(pump_until(&b, "got.length === 1"), "{}", ev(&b, "JSON.stringify([got, errors])"));
    assert_eq!(ev(&b, "got[0]"), "async 200 sync");
}

/// A terminated worker's answers go nowhere, and the page goes on.
#[test]
fn an_answer_for_a_terminated_worker_is_dropped() {
    let b = worker("fetch('a').then(function () { postMessage('late'); });");
    let request = relayed(&b);
    b.evaluate("w.terminate();").unwrap();
    answer(&b, &request, "text/plain", "x");
    for _ in 0..20 {
        b.run_timers(0, 100).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(ev(&b, "JSON.stringify([got, errors])"), "[[],[]]");
}

/// The scope's `onerror` takes the error's parts, and `true` handles it.
#[test]
fn onerror_in_the_scope_takes_the_errors_parts() {
    let b = worker(
        "onerror = function (m, f, l, c, e) { postMessage([m, f, typeof l, e.name].join()); return true; };\
         setTimeout(function () { throw new TypeError('mine'); });",
    );
    assert!(pump_until(&b, "got.length === 1"), "{}", ev(&b, "JSON.stringify([got, errors])"));
    assert_eq!(ev(&b, "got[0]"), "Uncaught TypeError: mine,http://a.test/dir/w.js,number,TypeError");
    b.run_timers(0, 100).unwrap();
    assert_eq!(ev(&b, "errors.length + ''"), "0");
}

/// A Blob made in the worker is readable there: by FileReader, and by fetch() of its URL.
#[test]
fn a_workers_blob_is_read_by_filereader_and_by_its_url() {
    let b = worker(
        "var blob = new Blob(['a', 'b'], { type: 'text/plain' }), r = new FileReader();\
         r.onload = function () { fetch(URL.createObjectURL(blob)).then(function (x) { return x.text(); })\
           .then(function (t) { postMessage([r.result, t].join()); }, function (e) { postMessage(String(e)); }); };\
         r.readAsText(blob);",
    );
    assert!(pump_until(&b, "got.length === 1"), "{}", ev(&b, "JSON.stringify([got, errors])"));
    assert_eq!(ev(&b, "got[0]"), "ab,ab");
}
