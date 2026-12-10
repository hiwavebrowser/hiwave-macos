//! `navigator.sendBeacon` (Beacon §3.2) queues a real POST through the
//! script-network bridge and returns true; it used to be a stub that sent
//! nothing and returned false. Expected values are Chromium 143's
//! (Playwright's build) against a loopback server, 2026-12-09:
//!
//! - `sendBeacon('/b1?x=1', '')` -> true, POST, `content-length: 0`,
//!   `content-type: text/plain;charset=UTF-8`, `sec-fetch-mode: no-cors`,
//!   with the page's cookies.
//! - a string body -> text/plain;charset=UTF-8; `URLSearchParams` ->
//!   application/x-www-form-urlencoded;charset=UTF-8; no data -> no body and
//!   no content-type; a Blob of type application/json -> mode `cors`.
//! - 70000 bytes -> false and nothing sent (the 64 KiB keepalive quota).
//! - an ftp: URL or no argument -> TypeError. `sendBeacon.length` is 1.
//!
//! Google's search shell reports through it (`/gen_204` beacons); the
//! engine side is played by the test.

use super::*;
use crate::net_bridge::NetRequest;

fn bindings() -> DomBindings {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_location(&url::Url::parse("http://site.test/dir/page.html").unwrap()).unwrap();
    b.enable_net_bridge().unwrap();
    b
}

fn ev(b: &DomBindings, script: &str) -> String {
    match b.evaluate(script).unwrap() {
        JsValue::String(s) => s,
        JsValue::Boolean(x) => x.to_string(),
        JsValue::Number(n) => format!("{n}"),
        other => format!("{other:?}"),
    }
}

fn content_type(r: &NetRequest) -> Option<&str> {
    r.headers.iter().find(|(n, _)| n == "content-type").map(|(_, v)| v.as_str())
}

#[test]
fn send_beacon_posts_and_returns_true() {
    let b = bindings();
    assert_eq!(ev(&b, "String(navigator.sendBeacon('/b1?x=1', ''))"), "true");
    b.run_jobs().unwrap();
    let reqs = b.take_net_requests();
    assert_eq!(reqs.len(), 1, "{reqs:?}");
    let r = &reqs[0];
    assert_eq!((r.method.as_str(), r.url.as_str()), ("POST", "http://site.test/b1?x=1"));
    assert_eq!((r.mode.as_str(), r.credentials.as_str()), ("no-cors", "include"));
    assert_eq!(content_type(r), Some("text/plain;charset=UTF-8"));
    assert_eq!(r.body_b64.as_deref(), Some(""));
}

#[test]
fn send_beacon_bodies_take_their_fetch_content_types() {
    let b = bindings();
    assert_eq!(
        ev(&b, "[navigator.sendBeacon('/s', 'hello'), navigator.sendBeacon('/n'), \
                 navigator.sendBeacon('/p', new URLSearchParams('a=1')), \
                 navigator.sendBeacon('/j', new Blob(['zz'], {type: 'application/json'}))].join()"),
        "true,true,true,true"
    );
    b.run_jobs().unwrap();
    let mut reqs = b.take_net_requests();
    reqs.sort_by(|a, b| a.url.cmp(&b.url));
    let by = |path: &str| reqs.iter().find(|r| r.url.ends_with(path)).unwrap_or_else(|| panic!("{path}: {reqs:?}"));
    assert_eq!((content_type(by("/s")), by("/s").body_b64.as_deref()), (Some("text/plain;charset=UTF-8"), Some("aGVsbG8=")));
    assert_eq!((content_type(by("/n")), by("/n").body_b64.as_deref()), (None, None));
    assert_eq!(content_type(by("/p")), Some("application/x-www-form-urlencoded;charset=UTF-8"));
    assert_eq!((by("/j").mode.as_str(), content_type(by("/j"))), ("cors", Some("application/json")));
    assert!(reqs.iter().all(|r| r.method == "POST" && r.credentials == "include"));
}

#[test]
fn send_beacon_over_the_quota_returns_false_and_sends_nothing() {
    let b = bindings();
    assert_eq!(ev(&b, "String(navigator.sendBeacon('/big', 'x'.repeat(70000)))"), "false");
    b.run_jobs().unwrap();
    assert!(b.take_net_requests().is_empty());
}

#[test]
fn send_beacon_rejects_bad_calls_as_chromium_does() {
    let b = bindings();
    let throws = |script: &str| ev(&b, &format!("(function () {{ try {{ {script}; return 'no error'; }} catch (e) {{ return e.name; }} }})()"));
    assert_eq!(throws("navigator.sendBeacon('ftp://x/', '')"), "TypeError");
    assert_eq!(throws("navigator.sendBeacon()"), "TypeError");
    assert_eq!(ev(&b, "String(navigator.sendBeacon.length)"), "1");
}

/// The bridge marks sendBeacon's request as a beacon (fire-and-forget for
/// the engine); a page's own fetch cannot claim it.
#[test]
fn only_send_beacon_requests_are_marked_beacons() {
    let b = bindings();
    b.evaluate("navigator.sendBeacon('/b', 'x'); fetch('/f', { method: 'POST', body: 'x', keepalive: true, beacon: true });").unwrap();
    b.run_jobs().unwrap();
    let reqs = b.take_net_requests();
    assert_eq!(reqs.len(), 2, "{reqs:?}");
    let by = |path: &str| reqs.iter().find(|r| r.url.ends_with(path)).unwrap();
    assert!(by("/b").beacon);
    assert!(!by("/f").beacon);
}
