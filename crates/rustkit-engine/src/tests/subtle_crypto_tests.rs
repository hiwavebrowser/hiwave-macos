//! `crypto.subtle` where it runs: a page's work is done on the crypto threads, and the page's loop must
//! take the results. The bindings' own tests (`web_subtle_tests`) hold Chrome's answers case by case; here
//! a page derives a key from a password, seals a text with it and opens it again.
//!
//! Expected: Chrome for Testing 148.0.7778.216, `docs/diagnostics/2027-01-02/subtle_crypto/probe3.js`
//! -> `cft148_secure3.json`.

use super::*;
use crate::as_the_app_tests::{both, load, AppPage};
use crate::script_net_tests::serve_routes;

const CHROME: &str = include_str!("../../../../docs/diagnostics/2027-01-02/subtle_crypto/cft148_secure3.json");

/// The recording's steps, in a page that shows the result.
const PAGE: &str = "<body><p id=out>waiting</p><script>
var s = crypto.subtle, enc = new TextEncoder(), iv = new Uint8Array(12).fill(3), key, sealed;
function hex(buf) { return Array.prototype.map.call(new Uint8Array(buf), function (b) { return ('0' + b.toString(16)).slice(-2); }).join(''); }
window.result = 'waiting';
s.importKey('raw', enc.encode('password'), 'PBKDF2', false, ['deriveKey']).then(function (base) {
    return s.deriveKey({ name: 'PBKDF2', salt: enc.encode('salt'), iterations: 200000, hash: 'SHA-256' }, base, { name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);
}).then(function (k) { key = k; return s.encrypt({ name: 'AES-GCM', iv: iv }, key, enc.encode('abc'));
}).then(function (c) { sealed = c; return s.decrypt({ name: 'AES-GCM', iv: iv }, key, c);
}).then(function (opened) {
    window.result = new TextDecoder().decode(opened) + ' ' + hex(sealed);
    document.getElementById('out').textContent = window.result;
}, function (e) { window.result = 'failed: ' + e.name + ' ' + e.message; });
</script></body>";

fn chrome() -> String {
    let value: serde_json::Value = serde_json::from_str(CHROME).unwrap();
    assert_eq!(value["chrome"], "148.0.7778.216");
    value["log"][0].as_str().unwrap().to_string()
}

fn page_url() -> (crate::script_net_tests::Server, Url) {
    let server = serve_routes(vec![("/", "text/html", PAGE.to_string())]);
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    (server, url)
}

#[test]
fn a_page_on_its_content_thread_gets_what_the_crypto_threads_made() {
    let (_server, url) = page_url();
    let page = AppPage::open(url);
    page.until("window.result", &chrome());
    page.until("document.getElementById('out').textContent", &chrome());
}

#[test]
fn a_load_has_the_crypto_work_of_the_page_either_way() {
    for config in both() {
        let app = config.post_load_requests_live;
        let (_server, url) = page_url();
        let mut engine = Engine::new(config).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 200, height: 100 }).expect("view");
        load(&mut engine, view, url);
        let result = engine.execute_script(view, "window.result").unwrap();
        assert_eq!(result, format!("String(\"{}\")", chrome()), "as the app: {app}");
    }
}

/// A live turn counts the page's work on the crypto threads as it counts a request, so that who waits for
/// the page to be quiet waits for it.
#[test]
fn a_live_turn_counts_crypto_work_that_is_out() {
    let page = "<body><script>
var s = crypto.subtle; window.result = 'waiting';
window.go = function () { s.importKey('raw', new Uint8Array(8), 'PBKDF2', false, ['deriveBits']).then(function (k) {
    return s.deriveBits({ name: 'PBKDF2', salt: new Uint8Array(4), iterations: 3000000, hash: 'SHA-512' }, k, 512); }).then(function () { window.result = 'done'; }); };
</script></body>";
    let server = serve_routes(vec![("/", "text/html", page.to_string())]);
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let mut engine = Engine::new(EngineConfig::as_the_app()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 200, height: 100 }).expect("view");
    load(&mut engine, view, url);
    engine.execute_script(view, "go()").unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let turn = rt.block_on(engine.pump_live_real(view, 1));
    assert_eq!(turn.in_flight, 1, "{turn:?}");
    let start = std::time::Instant::now();
    loop {
        let turn = rt.block_on(engine.pump_live_real(view, 16));
        if engine.execute_script(view, "window.result").unwrap() == "String(\"done\")" {
            assert_eq!(turn.in_flight, 0, "{turn:?}");
            break;
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(120), "the work did not end");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
