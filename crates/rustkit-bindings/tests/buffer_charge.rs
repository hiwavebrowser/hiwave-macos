//! gc-buffer-bytes at the web APIs: the bytes behind a clone, a worker's message, a fetch, XHR or
//! Blob result and an ImageData count for the collector while the page keeps them, and no longer.
//! `boa_gc::external_bytes` is per thread, so the tests do not disturb each other.

use rustkit_bindings::{DomBindings, NetDelivery};
use rustkit_dom::Document;
use rustkit_js::{JsRuntime, JsValue};
use std::rc::Rc;
use std::time::{Duration, Instant};

const M: usize = 1 << 20;

fn page() -> DomBindings {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(Document::parse_html("<html><head></head><body></body></html>").unwrap())).unwrap();
    b.set_location(&url::Url::parse("http://a.test/").unwrap()).unwrap();
    b.enable_net_bridge().unwrap();
    b.evaluate("var M = 1 << 20, k = null, src = new Uint8Array(M);").unwrap();
    b
}

fn settled() -> usize {
    boa_gc::force_collect();
    boa_gc::external_bytes()
}

/// Answer every queued request: a worker's script, or 1 MiB of zeros.
fn serve(b: &DomBindings, worker: &str) {
    for r in b.take_net_requests() {
        let body_b64 = if r.destination == "worker" { base64(worker.as_bytes()) } else { base64(&vec![0; M]) };
        let response = NetDelivery::Response {
            url: r.url,
            status: 200,
            status_text: "OK".into(),
            headers: vec![("content-type".into(), "text/javascript".into())],
            body_b64,
            kind: "basic".into(),
            redirected: false,
        };
        b.deliver_net_response(r.id, response).unwrap();
    }
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { T[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// Runs `script`, which leaves a buffer of 1 MiB in `k`; answers what it charges and what is left
/// once the page has dropped it.
fn kept_and_left(b: &DomBindings, base: usize, script: &str, worker: &str) -> (usize, usize) {
    b.evaluate(script).unwrap();
    let begun = Instant::now();
    while !matches!(b.evaluate("k !== null && (k.byteLength || k.data.length) === M").unwrap(), JsValue::Boolean(true)) {
        assert!(begun.elapsed() < Duration::from_secs(30), "no result: {script}");
        serve(b, worker);
        b.run_timers(0, 100).unwrap();
        std::thread::sleep(Duration::from_millis(1));
    }
    let kept = settled().saturating_sub(base);
    b.evaluate("k = null; x = null; w = null;").unwrap();
    (kept, settled().saturating_sub(base))
}

#[test]
fn a_kept_result_is_charged_and_a_dropped_one_is_not() {
    let b = page();
    b.evaluate("var x = null, w = null;").unwrap();
    let base = settled();
    let mut wrong = Vec::new();
    for script in [
        "k = structuredClone(src)",
        "k = structuredClone(src.buffer)",
        "new Blob([src]).arrayBuffer().then(function (a) { k = a; })",
        "fetch('/f').then(function (r) { return r.arrayBuffer(); }).then(function (a) { k = a; })",
        "x = new XMLHttpRequest(); x.open('GET', '/x'); x.responseType = 'arraybuffer'; x.onload = function () { k = this.response; }; x.send()",
        "k = new ImageData(512, 512)",
        "k = document.createElement('canvas').getContext('2d').createImageData(512, 512)",
        "k = document.createElement('canvas').getContext('2d').getImageData(0, 0, 512, 512)",
    ] {
        let (kept, left) = kept_and_left(&b, base, script, "");
        // A result may hold the bytes more than once; it may not hold them uncounted.
        if kept < M || left > M / 2 {
            wrong.push(format!("{script}: {kept} bytes charged while kept, {left} after"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_buffer_transferred_to_a_worker_and_back_is_charged_where_it_is() {
    let b = page();
    b.evaluate("var x = null, w = null, sent = new ArrayBuffer(M);").unwrap();
    let with_sent = settled();
    let (kept, left) = kept_and_left(
        &b,
        with_sent - M,
        "w = new Worker('http://a.test/w.js'); w.onmessage = function (e) { k = e.data; w.terminate(); }; \
         w.postMessage(sent, [sent])",
        "onmessage = function (e) { postMessage(e.data, [e.data]); };",
    );
    assert!(matches!(b.evaluate("sent.byteLength === 0").unwrap(), JsValue::Boolean(true)));
    // `sent` gave its bytes up and `k` has them: one buffer, not two.
    assert!((M..M + M / 2).contains(&kept), "{kept} bytes charged for the one buffer on the page");
    assert!(left < M / 2, "{left} bytes still charged after the page dropped it");
}
