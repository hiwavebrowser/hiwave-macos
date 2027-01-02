//! `crypto.subtle` (crypto_host.rs, web_subtle.js). What a page sees is Chrome for Testing 148.0.7778.216's,
//! recorded with `docs/diagnostics/2027-01-02/subtle_crypto/chrome.mjs`: `probe.js` on `https://a.test/`
//! (`cft148_secure.json`) and the short list on `http://a.test/` (`cft148_insecure.json`).
//!
//! The crypto threads are two for the process and tests run in parallel: a test that waits gives its
//! own work time, and the tests that fill the threads hold them for a moment only.

use super::*;
use std::time::{Duration, Instant};

const PROBE: &str = include_str!("../../../docs/diagnostics/2027-01-02/subtle_crypto/probe.js");
const SECURE: &str = include_str!("../../../docs/diagnostics/2027-01-02/subtle_crypto/cft148_secure.json");
const PROBE2: &str = include_str!("../../../docs/diagnostics/2027-01-02/subtle_crypto/probe2.js");
const SECURE2: &str = include_str!("../../../docs/diagnostics/2027-01-02/subtle_crypto/cft148_secure2.json");
const INSECURE: &str = include_str!("../../../docs/diagnostics/2027-01-02/subtle_crypto/cft148_insecure.json");

/// Not Chrome's, by name. The probe detaches its buffer with `structuredClone(buffer, { transfer: [buffer] })`,
/// which leaves the buffer whole in this engine (`ArrayBuffer.prototype.transfer` detaches it, and
/// `a_detached_buffer_is_data_of_no_bytes` holds Chrome's answer for that). Chrome signs no bytes:
/// `detached buffer: 81ba3957...`. When structuredClone detaches, this line goes.
const STRUCTURED_CLONE_KEEPS_THE_BUFFER: &str = "detached buffer: 473545e29298b84ec7fad7ed5c87d2b7c5838674461a63693c287130e8a38304";

fn page(url: &str) -> DomBindings {
    let bindings = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    bindings
        .set_document(Rc::new(Document::parse_html("<!DOCTYPE html><html><body><p>x</p></body></html>").unwrap()))
        .unwrap();
    bindings.set_location(&Url::parse(url).unwrap()).unwrap();
    bindings
}

fn ev(bindings: &DomBindings, script: &str) -> String {
    match bindings.evaluate(script).unwrap() {
        JsValue::String(s) => s,
        JsValue::Boolean(b) => b.to_string(),
        JsValue::Number(n) => n.to_string(),
        JsValue::Null => "null".to_string(),
        JsValue::Undefined => "undefined".to_string(),
        other => panic!("{script} evaluated to {other:?}"),
    }
}

/// Runs the page's turns until `done` is true in it: a turn takes what the crypto threads ended.
fn turns_until(bindings: &DomBindings, done: &str, limit: Duration) {
    let start = Instant::now();
    while ev(bindings, done) != "true" {
        assert!(start.elapsed() < limit, "`{done}` is not true after {limit:?}");
        bindings.run_timers(0, 1_000).unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn recorded(json: &str) -> Vec<String> {
    let value: serde_json::Value = serde_json::from_str(json).unwrap();
    assert_eq!(value["chrome"], "148.0.7778.216");
    value["log"].as_array().unwrap().iter().map(|line| line.as_str().unwrap().to_string()).collect()
}

#[test]
fn a_page_gets_chromes_answers_from_crypto_subtle() {
    let b = page("https://a.test/");
    b.evaluate(PROBE).unwrap();
    turns_until(&b, "window.cryptoDone === true", Duration::from_secs(120));
    let ours: Vec<String> = serde_json::from_str(&ev(&b, "JSON.stringify(window.cryptoLog)")).unwrap();
    let chrome = recorded(SECURE);
    let differing: Vec<String> = (0..chrome.len().max(ours.len()))
        .filter(|&i| chrome.get(i) != ours.get(i))
        .filter(|&i| ours.get(i).map(String::as_str) != Some(STRUCTURED_CLONE_KEEPS_THE_BUFFER))
        .map(|i| format!("chrome: {}\n  ours: {}", chrome.get(i).map_or("(no line)", |s| s), ours.get(i).map_or("(no line)", |s| s)))
        .collect();
    assert!(differing.is_empty(), "{} of {} lines differ from Chrome 148:\n{}", differing.len(), chrome.len(), differing.join("\n"));
    assert!(ours.iter().any(|line| line == STRUCTURED_CLONE_KEEPS_THE_BUFFER), "the named difference is gone: remove it");
    assert_eq!(b.crypto_jobs_in_flight(), 0);
}

/// Not Chrome's, by name: the engine's line for each, so that a repair shows here.
const KNOWN2: &[&str] = &[
    // An AES-GCM IV of more than 64 bytes is refused here (`rustkit_crypto::GCM_IV_MAX`); Chrome takes any
    // length (`ArrayBuffer(19) 7c657361...` for 65 bytes, 19 bytes for 1024).
    "encrypt, iv of 65 bytes: threw OperationError | The IV is longer than this engine takes [DOMException]",
    "encrypt, iv of 1024 bytes: threw OperationError | The IV is longer than this engine takes [DOMException]",
    // wrapKey and unwrapKey are not done yet; Chrome wraps (48 bytes).
    "wrapKey raw with aes-gcm: threw NotSupportedError | Failed to execute 'wrapKey' on 'SubtleCrypto': wrapKey is not done by this engine [DOMException]",
    // structuredClone does not know a CryptoKey and gives a plain object; Chrome gives a key.
    "structuredClone of a key: false true {}",
    // A function of the engine's own scripts prints its source (BroadcastChannel and the others do too);
    // Chrome prints `function CryptoKey() { [native code] }`.
    "a key as JSON: {} [object CryptoKey] function CryptoKey() { throw n",
];

#[test]
fn the_members_of_the_dictionaries_and_the_lengths_are_read_as_chrome_reads_them() {
    let b = page("https://a.test/");
    b.evaluate(PROBE2).unwrap();
    turns_until(&b, "window.cryptoDone === true", Duration::from_secs(120));
    let ours: Vec<String> = serde_json::from_str(&ev(&b, "JSON.stringify(window.cryptoLog)")).unwrap();
    let chrome = recorded(SECURE2);
    let differing: Vec<String> = (0..chrome.len().max(ours.len()))
        .filter(|&i| chrome.get(i) != ours.get(i))
        .filter(|&i| !ours.get(i).is_some_and(|line| KNOWN2.contains(&line.as_str())))
        .map(|i| format!("chrome: {}\n  ours: {}", chrome.get(i).map_or("(no line)", |s| s), ours.get(i).map_or("(no line)", |s| s)))
        .collect();
    assert!(differing.is_empty(), "{} of {} lines differ from Chrome 148:\n{}", differing.len(), chrome.len(), differing.join("\n"));
    for known in KNOWN2 {
        assert!(ours.iter().any(|line| line == known), "a named difference is gone, remove it: {known}");
    }
}

#[test]
fn a_document_that_is_no_secure_context_has_no_subtle() {
    let b = page("http://a.test/");
    let ours: Vec<String> = serde_json::from_str(&ev(
        &b,
        "JSON.stringify(['secure=' + isSecureContext, 'crypto=' + typeof crypto, 'subtle=' + typeof crypto.subtle, \
         'getRandomValues=' + typeof crypto.getRandomValues, 'randomUUID=' + typeof crypto.randomUUID, \
         'SubtleCrypto=' + typeof SubtleCrypto, 'CryptoKey=' + typeof CryptoKey, \"'subtle' in crypto=\" + ('subtle' in crypto)])",
    ))
    .unwrap();
    assert_eq!(ours, recorded(INSECURE));
    // The machine itself is one, by name and by address, as the page's own `isSecureContext` says.
    for url in ["http://localhost:8080/", "http://127.0.0.1/", "https://a.test/", "file:///tmp/a.html"] {
        let b = page(url);
        assert_eq!(ev(&b, "isSecureContext + ' ' + typeof crypto.subtle + ' ' + typeof crypto.randomUUID + ' ' + typeof CryptoKey"), "true object function function", "{url}");
    }
}

#[test]
fn a_key_is_used_twice_and_its_results_come_as_tasks_in_the_order_the_work_ended() {
    let b = page("https://a.test/");
    ev(
        &b,
        "var log = [], s = crypto.subtle, enc = new TextEncoder(); \
         function hex(buf) { return Array.prototype.map.call(new Uint8Array(buf), function (x) { return ('0' + x.toString(16)).slice(-2); }).join(''); } \
         s.importKey('raw', new Uint8Array(32).fill(2), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign', 'verify']).then(function (k) { \
             window.k = k; \
             setTimeout(function () { log.push('timer'); }, 0); \
             s.sign('HMAC', k, enc.encode('abc')).then(function (sig) { log.push('first ' + hex(sig).slice(0, 8)); \
                 return s.verify('HMAC', k, sig, enc.encode('abc')); }).then(function (ok) { log.push('verified ' + ok); \
                 return s.sign('HMAC', k, enc.encode('abc')); }).then(function (sig) { log.push('second ' + hex(sig).slice(0, 8)); window.done = true; }); \
             Promise.resolve().then(function () { log.push('micro'); }); \
             log.push('sync'); \
         }); 0",
    );
    turns_until(&b, "window.done === true", Duration::from_secs(60));
    // The signature is Chrome's for this key and text (`sign hmac` of the recording); a result never comes
    // before the microtasks of the task that asked.
    let log = ev(&b, "log.join('|')");
    assert!(log.starts_with("sync|micro|"), "{log}");
    assert!(log.ends_with("first 473545e2|verified true|second 473545e2"), "{log}");
}

#[test]
fn work_that_is_out_is_counted_and_a_result_that_waits_asks_for_a_turn() {
    let b = page("https://a.test/");
    assert_eq!((b.crypto_jobs_in_flight(), b.crypto_results_waiting()), (0, 0));
    ev(
        &b,
        "var s = crypto.subtle; window.state = 'asked'; \
         s.importKey('raw', new TextEncoder().encode('password'), 'PBKDF2', false, ['deriveBits']).then(function (k) { \
             window.state = 'started'; \
             return s.deriveBits({ name: 'PBKDF2', salt: new Uint8Array(4), iterations: 400000, hash: 'SHA-256' }, k, 256); }).then(function () { window.state = 'done'; }); 0",
    );
    assert_eq!(ev(&b, "window.state"), "started");
    assert_eq!(b.crypto_jobs_in_flight(), 1);
    // No turn is run here: the result waits, and the page's next timer is due for it.
    let start = Instant::now();
    while b.crypto_results_waiting() == 0 {
        assert!(start.elapsed() < Duration::from_secs(60), "the work did not end");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(b.crypto_jobs_in_flight(), 0);
    assert_eq!((b.next_timer_delay(), b.next_timer_delay_exact()), (Some(0), Some(0.0)));
    assert_eq!(ev(&b, "window.state"), "started", "a result comes in a turn, not by itself");
    turns_until(&b, "window.state === 'done'", Duration::from_secs(10));
    assert_eq!((b.crypto_results_waiting(), b.next_timer_delay()), (0, None));
}

/// Not Chrome's, by name: digest does not count its arguments (web_crypto.js says why), so data given as
/// `undefined` is answered as data that was not given. Chrome: "The provided value is not of type
/// '(ArrayBuffer or ArrayBufferView)'." Both are a TypeError.
const DIGEST_DATA_UNDEFINED: &str =
    "digest, data undefined: TypeError: Failed to execute 'digest' on 'SubtleCrypto': 2 arguments required, but only 1 present.";

#[test]
fn digest_without_data_is_refused_as_in_chrome_but_for_the_text_of_one_case() {
    let b = page("https://a.test/");
    b.evaluate(include_str!("../../../docs/diagnostics/2027-01-02/subtle_crypto/probe4.js")).unwrap();
    turns_until(&b, "window.cryptoDone === true", Duration::from_secs(30));
    let ours: Vec<String> = serde_json::from_str(&ev(&b, "JSON.stringify(window.cryptoLog)")).unwrap();
    let chrome = recorded(include_str!("../../../docs/diagnostics/2027-01-02/subtle_crypto/cft148_secure4.json"));
    assert_eq!(chrome.len(), 2);
    assert!(chrome[0].starts_with("digest, data undefined: TypeError: "), "{}", chrome[0]);
    assert_eq!(ours[0], DIGEST_DATA_UNDEFINED, "the named difference is gone: compare with Chrome's line and remove it");
    assert_eq!(ours[1], chrome[1]);
}

#[test]
fn a_detached_buffer_is_data_of_no_bytes() {
    let b = page("https://a.test/");
    ev(
        &b,
        "var s = crypto.subtle, d = new Uint8Array([97, 98, 99]); d.buffer.transfer(); \
         s.importKey('raw', new Uint8Array(32).fill(2), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']).then(function (k) { \
             return s.sign('HMAC', k, d); }).then(function (sig) { \
             window.got = Array.prototype.map.call(new Uint8Array(sig), function (x) { return ('0' + x.toString(16)).slice(-2); }).join(''); }); 0",
    );
    turns_until(&b, "typeof window.got === 'string'", Duration::from_secs(60));
    // Chrome 148, `detached buffer` and `sign hmac, empty data` of the recording.
    assert_eq!(ev(&b, "window.got"), "81ba3957d0c7bef2ebce776fccbc3f15c999b331021e1f5d8afcd85d84bca06f");
}

/// The host functions alone, with no page script between: what a key may do is the host's own record.
mod host {
    use crate::crypto_host::{self, usage};
    use rustkit_js::{JsRuntime, JsValue};
    use serde_json::{json, Value};
    use std::time::{Duration, Instant};

    pub(super) struct Host {
        runtime: JsRuntime,
        pub guard: Option<crypto_host::Guard>,
        next: u64,
    }

    impl Host {
        pub fn new() -> Host {
            let mut runtime = JsRuntime::new().unwrap();
            let guard = crypto_host::install(&mut runtime).unwrap();
            Host { runtime, guard: Some(guard), next: 1 }
        }

        fn call(&mut self, script: &str) -> Value {
            match self.runtime.evaluate_script(script).unwrap() {
                JsValue::String(s) => serde_json::from_str(&s).unwrap(),
                other => panic!("{script} gave {other:?}"),
            }
        }

        fn stash(&mut self, bytes: &[u8]) -> u64 {
            self.next += 1;
            self.runtime.stash_bytes(self.next, bytes.to_vec());
            self.next
        }

        pub fn import(&mut self, alg: Value, bytes: &[u8], extractable: bool, usages: u8) -> Value {
            let key = self.stash(bytes);
            let params = json!({ "alg": alg, "extractable": extractable, "usages": usages }).to_string();
            self.call(&format!("__rustkit_subtle_key('import', {params:?}, {key})"))
        }

        pub fn export(&mut self, handle: u64) -> Value {
            self.call(&format!("__rustkit_subtle_key('export', '{{\"h\":{handle}}}', -1)"))
        }

        /// Starts `op` with `params`; `bytes` are stashed under the names given.
        pub fn start(&mut self, op: &str, mut params: Value, bytes: &[(&str, &[u8])]) -> Value {
            for (name, value) in bytes {
                params[*name] = json!(self.stash(value));
            }
            self.call(&format!("__rustkit_subtle_start('{op}', {:?})", params.to_string()))
        }

        pub fn poll(&mut self) -> Value {
            self.call("__rustkit_subtle_poll()")
        }

        /// Polls until a result is there.
        pub fn result(&mut self, limit: Duration) -> Value {
            let start = Instant::now();
            loop {
                let got = self.poll();
                if let Some(first) = got.as_array().and_then(|list| list.first()) {
                    return first.clone();
                }
                assert!(start.elapsed() < limit, "no result after {limit:?}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }

    fn error(answer: &Value) -> String {
        format!("{} | {}", answer["e"][0].as_str().unwrap_or("(none)"), answer["e"][1].as_str().unwrap_or("(none)"))
    }

    fn hmac() -> Value {
        json!({ "name": "HMAC", "hash": "SHA-256" })
    }

    const USAGE: &str = "InvalidAccessError | key.usages does not permit this operation";
    const ALGORITHM: &str = "InvalidAccessError | key.algorithm does not match that of operation";

    #[test]
    fn the_host_refuses_what_a_keys_usages_do_not_allow() {
        let mut h = Host::new();
        let sign_only = h.import(hmac(), &[2; 32], false, usage::SIGN)["h"].as_u64().unwrap();
        let verify_only = h.import(hmac(), &[2; 32], false, usage::VERIFY)["h"].as_u64().unwrap();
        let encrypt_only = h.import(json!({ "name": "AES-GCM" }), &[1; 16], false, usage::ENCRYPT)["h"].as_u64().unwrap();
        let bits_only = h.import(json!({ "name": "PBKDF2" }), b"password", false, usage::DERIVE_BITS)["h"].as_u64().unwrap();
        let key_only = h.import(json!({ "name": "HKDF" }), &[2; 32], false, usage::DERIVE_KEY)["h"].as_u64().unwrap();

        let hm = json!({ "name": "HMAC" });
        assert_eq!(error(&h.start("verify", json!({ "alg": hm, "h": sign_only }), &[("data", b"abc"), ("sig", &[0; 32])])), USAGE);
        assert_eq!(error(&h.start("sign", json!({ "alg": hm, "h": verify_only }), &[("data", b"abc")])), USAGE);
        let gcm = json!({ "name": "AES-GCM" });
        assert_eq!(error(&h.start("decrypt", json!({ "alg": gcm, "h": encrypt_only }), &[("data", &[0; 32]), ("iv", &[3; 12])])), USAGE);
        let pbkdf2 = json!({ "name": "PBKDF2", "hash": "SHA-256", "iterations": 1 });
        let derived = json!({ "name": "AES-GCM", "length": 128 });
        assert_eq!(
            error(&h.start("deriveKey", json!({ "alg": pbkdf2, "h": bits_only, "derived": derived, "extractable": true, "usages": usage::ENCRYPT }), &[("salt", b"salt")])),
            USAGE
        );
        let hkdf = json!({ "name": "HKDF", "hash": "SHA-256" });
        assert_eq!(error(&h.start("deriveBits", json!({ "alg": hkdf, "h": key_only, "length": 128 }), &[("salt", b"s"), ("info", b"i")])), USAGE);

        // A key of another algorithm, whatever its usages; and a number that is no key of this document.
        assert_eq!(error(&h.start("sign", json!({ "alg": hm, "h": encrypt_only }), &[("data", b"abc")])), ALGORITHM);
        assert_eq!(error(&h.start("encrypt", json!({ "alg": gcm, "h": sign_only }), &[("data", b"abc"), ("iv", &[3; 12])])), ALGORITHM);
        assert_eq!(error(&h.start("sign", json!({ "alg": hm, "h": 999 }), &[("data", b"abc")])), ALGORITHM);
        assert_eq!(h.guard.as_ref().unwrap().in_flight(), 0, "nothing refused was queued");

        // What is allowed runs, twice with the same key.
        for _ in 0..2 {
            assert!(h.start("sign", json!({ "alg": hm, "h": sign_only }), &[("data", b"abc")])["id"].is_u64());
            assert_eq!(h.result(Duration::from_secs(30))[1], "b");
        }

        // A key is made only with usages its algorithm has.
        assert_eq!(error(&h.import(hmac(), &[2; 32], false, usage::SIGN | usage::ENCRYPT)), "SyntaxError | Cannot create a key using the specified key usages.");
        assert_eq!(error(&h.import(json!({ "name": "AES-GCM" }), &[1; 16], false, usage::SIGN)), "SyntaxError | Cannot create a key using the specified key usages.");
        assert_eq!(error(&h.import(hmac(), &[2; 32], false, 0)), "SyntaxError | Usages cannot be empty when creating a key.");
    }

    #[test]
    fn the_host_gives_the_bytes_of_an_extractable_key_only() {
        let mut h = Host::new();
        let kept = h.import(hmac(), &[2; 32], false, usage::SIGN)["h"].as_u64().unwrap();
        let open = h.import(hmac(), &[2; 32], true, usage::SIGN)["h"].as_u64().unwrap();
        for _ in 0..2 {
            assert_eq!(error(&h.export(kept)), "InvalidAccessError | key is not extractable");
            assert!(h.export(open)["b"].is_u64());
        }
        assert_eq!(error(&h.export(999)), "InvalidAccessError | key is not extractable");
        // A key to derive from is never extractable, and a key derived as not extractable is not.
        assert_eq!(error(&h.import(json!({ "name": "PBKDF2" }), b"password", true, usage::DERIVE_BITS)), "SyntaxError | KDF keys must set extractable=false");
        let base = h.import(json!({ "name": "PBKDF2" }), b"password", false, usage::DERIVE_KEY)["h"].as_u64().unwrap();
        assert_eq!(error(&h.export(base)), "InvalidAccessError | key is not extractable");
        let pbkdf2 = json!({ "name": "PBKDF2", "hash": "SHA-256", "iterations": 2 });
        let derived = json!({ "name": "AES-GCM", "length": 256 });
        for (extractable, exported) in [(false, false), (true, true)] {
            let params = json!({ "alg": pbkdf2, "h": base, "derived": derived, "extractable": extractable, "usages": usage::ENCRYPT });
            assert!(h.start("deriveKey", params, &[("salt", b"salt")])["id"].is_u64());
            let made = h.result(Duration::from_secs(30));
            assert_eq!(made[1], "k", "{made}");
            assert_eq!(h.export(made[2]["h"].as_u64().unwrap())["b"].is_u64(), exported);
        }
    }

    #[test]
    fn a_documents_keys_are_its_own() {
        let (mut a, mut b) = (Host::new(), Host::new());
        let key = a.import(hmac(), &[2; 32], true, usage::SIGN)["h"].as_u64().unwrap();
        let hm = json!({ "name": "HMAC" });
        assert_eq!(error(&b.start("sign", json!({ "alg": hm, "h": key }), &[("data", b"abc")])), ALGORITHM);
        assert_eq!(error(&b.export(key)), "InvalidAccessError | key is not extractable");
        assert!(a.export(key)["b"].is_u64());
    }

    #[test]
    fn the_engines_limits_are_answered_with_an_error() {
        let mut h = Host::new();
        let limit = |answer: &Value| answer["e"][0] == "OperationError";
        let base = h.import(json!({ "name": "PBKDF2" }), b"password", false, usage::DERIVE_BITS)["h"].as_u64().unwrap();
        let pbkdf2 = |iterations: u64| json!({ "name": "PBKDF2", "hash": "SHA-256", "iterations": iterations });
        assert!(limit(&h.start("deriveBits", json!({ "alg": pbkdf2(crypto_host::MAX_ITERATIONS + 1), "h": base, "length": 256 }), &[("salt", b"s")])));
        // Iterations times blocks: 32 bytes are one block of SHA-256, 64 are two.
        assert!(limit(&h.start("deriveBits", json!({ "alg": pbkdf2(crypto_host::MAX_PBKDF2_WORK / 2 + 1), "h": base, "length": 512 }), &[("salt", b"s")])));
        let aes = h.import(json!({ "name": "AES-GCM" }), &[1; 16], false, usage::ENCRYPT)["h"].as_u64().unwrap();
        let gcm = json!({ "name": "AES-GCM" });
        assert!(limit(&h.start("encrypt", json!({ "alg": gcm, "h": aes }), &[("data", b"abc"), ("iv", &[3; 65])])));
        assert_eq!(h.guard.as_ref().unwrap().in_flight(), 0);

        // As many jobs as the document may have queued, and one more. They are long; the document's end drops them.
        let long = json!({ "alg": pbkdf2(crypto_host::MAX_ITERATIONS), "h": base, "length": 256 });
        for n in 0..crypto_host::MAX_JOBS {
            assert!(h.start("deriveBits", long.clone(), &[("salt", b"s")])["id"].is_u64(), "job {n}");
        }
        assert!(limit(&h.start("deriveBits", long.clone(), &[("salt", b"s")])));
        assert_eq!(h.guard.as_ref().unwrap().in_flight(), crypto_host::MAX_JOBS);
        h.guard = None;
    }

    #[test]
    fn a_document_that_goes_gives_its_threads_back_and_a_long_queue_holds_one() {
        // Two documents with long work each: both threads are theirs for as long as they live.
        let long = |h: &mut Host, jobs: usize| {
            let base = h.import(json!({ "name": "PBKDF2" }), b"password", false, usage::DERIVE_BITS)["h"].as_u64().unwrap();
            // The most one call may ask: 10,000,000 iterations for four blocks of SHA-512.
            let alg = json!({ "name": "PBKDF2", "hash": "SHA-512", "iterations": crypto_host::MAX_ITERATIONS });
            for _ in 0..jobs {
                assert!(h.start("deriveBits", json!({ "alg": alg, "h": base, "length": 2048 }), &[("salt", b"s")])["id"].is_u64());
            }
        };
        let (mut first, mut second, mut quick) = (Host::new(), Host::new(), Host::new());
        long(&mut first, 3);
        long(&mut second, 1);
        let key = quick.import(hmac(), &[2; 32], false, usage::SIGN)["h"].as_u64().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(quick.start("sign", json!({ "alg": { "name": "HMAC" }, "h": key }), &[("data", b"abc")])["id"].is_u64());
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(quick.poll(), json!([]), "both threads are busy with the long work");

        // One of them goes: its thread is free at its work's next slice, and the quick job runs, though the
        // other document still has a queue of three.
        // Three seconds: the long work would take many times that to end by itself, and a slice is
        // a few milliseconds.
        second.guard = None;
        assert_eq!(quick.result(Duration::from_secs(3))[1], "b");
        assert!(first.guard.as_ref().unwrap().in_flight() >= 2, "the long queue is still there");
        first.guard = None;
    }
}
