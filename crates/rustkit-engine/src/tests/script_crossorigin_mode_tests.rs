//! SCRIPT-CROSSORIGIN-MODE: a classic `<script crossorigin>` is a CORS request, as in Chrome 148.
//!
//! Chrome for Testing 148.0.7778.216 on the same pages (`crossorigin_probe.mjs`,
//! docs/diagnostics/2026-12-16/request-dest-headers/chrome-148-crossorigin.json): a page on one loopback port
//! loads classic scripts from another port. With `crossorigin` the request reads `Sec-Fetch-Mode: cors`; a
//! response without Access-Control-Allow-Origin is a network error (the script does not run, the element fires
//! `error`); one with it runs with its errors in full. Without `crossorigin`: `no-cors`, runs, muted
//! ("Script error."). A script-inserted `crossorigin` script is the same. (Its `Origin` header is
//! CORS-ORIGIN-HEADER's.)
//!
//! A loopback page may reach only its own origin (`page_address_policy`), so two loopback ports cannot stand
//! in for two origins. The test serves both through a stand-in replay proxy instead, as `tools/replay/server.py`
//! does: the page is `https://a.test/`, the scripts are on `https://b.test`, and one loopback server answers
//! each by its `x-original-url`. (https keeps them potentially trustworthy, so `Sec-Fetch-Mode` is sent.)
//!
//! Runs in the engine headless lib suite (gate stage 1).

use super::*;
use std::collections::HashMap;
use std::io::{Read, Write};
use crate::test_server::TcpListener;
use std::sync::{Arc, Mutex};

type Seen = Arc<Mutex<HashMap<String, String>>>;

const PAGE: &str = "https://a.test/";
const OTHER: &str = "https://b.test";
const THIRD: &str = "https://c.test";

/// A stand-in replay proxy on loopback: [`PAGE`] answers `page`; any other URL is a script that records itself
/// and throws, with Access-Control-Allow-Origin (the request's Origin) only when its path says `allowed` and
/// the request has an Origin. Records each script path's Sec-Fetch-Mode and Origin.
fn serve(page: String, seen: Seen) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let (page, seen) = (page.clone(), seen.clone());
            std::thread::spawn(move || {
                let mut head = Vec::new();
                let mut buf = [0u8; 4096];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&head).to_string();
                let header = |name: &str| {
                    head.lines()
                        .find_map(|l| {
                            l.split_once(':')
                                .filter(|(n, _)| n.eq_ignore_ascii_case(name))
                        })
                        .map(|(_, v)| v.trim().to_string())
                };
                let original = header("x-original-url").unwrap_or_default();
                let path = original
                    .strip_prefix(OTHER)
                    .unwrap_or(&original)
                    .to_string();
                // As CORS servers commonly do, the answer allows the request's own Origin, and only when it
                // has one: a CORS request sent without Origin is refused.
                let origin = header("origin");
                // #1967 R2: redirected crossorigin scripts. A 302 also allows the request's Origin only when
                // its path says `allowed`.
                let location = match path.as_str() {
                    "/redir-allowed.js" => Some(format!("{OTHER}/redir-target-allowed.js")),
                    "/xredir-allowed.js" => Some(format!("{THIRD}/xredir-target-allowed.js")),
                    "/redir-bare.js" => Some(format!("{OTHER}/redir-bare-target-allowed.js")),
                    _ => None,
                };
                if let Some(location) = location {
                    seen.lock().unwrap().insert(
                        path.clone(),
                        format!("{} origin={}", header("sec-fetch-mode").unwrap_or_else(|| "-".into()), origin.as_deref().unwrap_or("-")),
                    );
                    let acao = origin
                        .filter(|_| path.contains("allowed"))
                        .map(|o| format!("access-control-allow-origin: {o}\r\n"))
                        .unwrap_or_default();
                    let reply = format!("HTTP/1.1 302 Found\r\nlocation: {location}\r\n{acao}content-length: 0\r\nconnection: close\r\n\r\n");
                    let _ = stream.write_all(reply.as_bytes());
                    return;
                }
                let (ct, body, acao) = match original.as_str() {
                    PAGE => ("text/html", page.clone(), None),
                    _ => {
                        seen.lock().unwrap().insert(
                            path.clone(),
                            format!(
                                "{} origin={}",
                                header("sec-fetch-mode").unwrap_or_else(|| "-".into()),
                                origin.as_deref().unwrap_or("-")
                            ),
                        );
                        (
                            "text/javascript",
                            format!(
                                "window.ran = (window.ran || []).concat({path:?}); throw new Error(\"thrown in {}\");",
                                path.trim_start_matches('/')
                            ),
                            origin.filter(|_| path.contains("allowed")),
                        )
                    }
                };
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: {ct}\r\n{}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    acao.map(|o| format!("access-control-allow-origin: {o}\r\n")).unwrap_or_default(),
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            });
        }
    });
    port
}

struct Loaded {
    ran: String,
    errors: String,
    element_errors: String,
    seen: HashMap<String, String>,
}

fn load() -> Loaded {
    let seen: Seen = Default::default();
    let b = OTHER;
    let page = format!(
        r#"<!doctype html><script>
window.errors = []; window.elementErrors = [];
window.onerror = function (msg) {{ window.errors.push(String(msg)); }};
document.addEventListener('error', function (e) {{ if (e.target && e.target.src) window.elementErrors.push(new URL(e.target.src).pathname); }}, true);
</script>
<script src="{b}/co-allowed.js" crossorigin></script>
<script src="{b}/co-denied.js" crossorigin></script>
<script src="{b}/plain.js"></script>
<script>var s = document.createElement('script'); s.crossOrigin = 'anonymous'; s.src = '{b}/inserted-co-denied.js'; document.head.appendChild(s);
var t = document.createElement('script'); t.crossOrigin = 'anonymous'; t.src = '{b}/inserted-co-allowed.js'; document.head.appendChild(t);</script>
<script src="{b}/redir-allowed.js" crossorigin></script>
<script src="{b}/xredir-allowed.js" crossorigin></script>
<script src="{b}/redir-bare.js" crossorigin></script>"#
    );
    let port = serve(page, seen.clone());
    let proxy = Url::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    let mut engine = Engine::new(EngineConfig {
        replay_proxy: Some(proxy),
        ..EngineConfig::default()
    })
    .expect("engine");
    let view = engine
        .create_headless_view(Bounds {
            x: 0,
            y: 0,
            width: 300,
            height: 200,
        })
        .expect("view");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(engine.load_url(view, Url::parse(PAGE).unwrap()))
        .expect("loads");
    for _ in 0..20 {
        rt.block_on(engine.pump_live(view, 25));
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let read = |engine: &mut Engine, expr: &str| engine.execute_script(view, expr).unwrap();
    let seen = seen.lock().unwrap().clone();
    Loaded {
        ran: read(
            &mut engine,
            "JSON.stringify((window.ran || []).slice().sort())",
        ),
        errors: read(&mut engine, "JSON.stringify(window.errors)"),
        element_errors: read(
            &mut engine,
            "JSON.stringify(window.elementErrors.slice().sort())",
        ),
        seen,
    }
}

#[test]
fn a_crossorigin_script_is_a_cors_request() {
    let l = load();
    for path in [
        "/co-allowed.js",
        "/co-denied.js",
        "/inserted-co-denied.js",
        "/inserted-co-allowed.js",
    ] {
        assert_eq!(
            l.seen.get(path).map(String::as_str),
            Some("cors origin=https://a.test"),
            "{path}: {:?}",
            l.seen
        );
    }
    assert_eq!(
        l.seen.get("/plain.js").map(String::as_str),
        Some("no-cors origin=-"),
        "{:?}",
        l.seen
    );
}

#[test]
fn a_crossorigin_script_the_cors_check_refuses_does_not_run_and_fires_error() {
    let l = load();
    assert!(!l.ran.contains("co-denied"), "ran: {}", l.ran);
    assert!(
        l.ran.contains("/co-allowed.js") && l.ran.contains("/plain.js"),
        "ran: {}",
        l.ran
    );
    assert!(
        l.element_errors.contains("/co-denied.js")
            && l.element_errors.contains("/inserted-co-denied.js"),
        "element errors: {}",
        l.element_errors
    );
}

#[test]
fn a_crossorigin_script_the_cors_check_allows_reports_its_errors_in_full() {
    let l = load();
    assert!(
        l.errors.contains("thrown in co-allowed.js"),
        "errors: {}",
        l.errors
    );
    assert!(
        l.errors.contains("thrown in inserted-co-allowed.js"),
        "errors: {}",
        l.errors
    );
    assert!(
        l.errors.contains("Script error."),
        "the plain cross-origin script stays muted: {}",
        l.errors
    );
    assert!(
        !l.errors.contains("thrown in plain.js"),
        "errors: {}",
        l.errors
    );
}

/// #1967 R2 (6376322098): a redirected `<script crossorigin>`, as Chrome 148 runs it
/// (docs/diagnostics/2026-12-16/request-dest-headers/chrome-148-crossorigin-redirect.json). Within the other
/// origin the followed hop keeps the page's `Origin` and the script runs. Across to a third origin the hop's
/// `Origin` is `null`, its Access-Control-Allow-Origin `null` passes, and the script runs. A redirect whose 302
/// carries no Access-Control-Allow-Origin is a network error: every hop of a CORS request is checked.
#[test]
fn a_redirected_crossorigin_script_keeps_its_origin_and_is_checked_on_every_hop() {
    let l = load();
    assert_eq!(l.seen.get("/redir-target-allowed.js").map(String::as_str), Some("cors origin=https://a.test"), "{:?}", l.seen);
    assert_eq!(
        l.seen.get("https://c.test/xredir-target-allowed.js").map(String::as_str),
        Some("cors origin=null"),
        "{:?}",
        l.seen
    );
    assert!(l.ran.contains("/redir-target-allowed.js"), "ran: {}", l.ran);
    assert!(l.ran.contains("https://c.test/xredir-target-allowed.js"), "ran: {}", l.ran);
    assert!(!l.ran.contains("redir-bare"), "ran: {}", l.ran);
    assert!(l.element_errors.contains("/redir-bare.js"), "element errors: {}", l.element_errors);
}

/// `page` loaded at [`PAGE`] and given 500 ms of live turns.
fn settled(page: &str) -> (Engine, EngineViewId) {
    let port = serve(page.to_string(), Default::default());
    let mut engine = Engine::new(EngineConfig {
        replay_proxy: Some(Url::parse(&format!("http://127.0.0.1:{port}")).unwrap()),
        ..EngineConfig::default()
    })
    .expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, Url::parse(PAGE).unwrap())).expect("loads");
    for _ in 0..20 {
        rt.block_on(engine.pump_live(view, 25));
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    (engine, view)
}

/// A `data:` script with `crossorigin` runs: a data: URL is no server that could answer the CORS check
/// (Fetch, scheme fetch). instagram.com ships its loader stubs this way. Chrome for Testing 148.0.7778.216 on
/// the same tags (docs/diagnostics/2026-12-21/data-script-crossorigin.json): both run, `load` fires, and
/// what they throw is reported in full.
#[test]
fn a_crossorigin_data_script_runs() {
    let page = r#"<!doctype html><script>
window.log = []; window.onerror = function (msg) { window.log.push(String(msg)); };</script>
<script crossorigin="anonymous" onload="log.push('load parser')" onerror="log.push('error parser')" src="data:application/x-javascript; charset=utf-8;base64,bG9nLnB1c2goJ3JhbiBwYXJzZXInKTsgdGhyb3cgbmV3IEVycm9yKCd0aHJvd24gaW4gcGFyc2VyJyk7"></script>
<script>var s = document.createElement('script'); s.crossOrigin = 'anonymous';
s.onload = function () { log.push('load inserted'); }; s.onerror = function () { log.push('error inserted'); };
s.src = "data:text/javascript,log.push('ran inserted')"; document.head.appendChild(s);</script>"#;
    let (mut engine, view) = settled(page);
    let log = engine.execute_script(view, "log.join('; ')").unwrap();
    // Chrome also fires `load` at the parser's script; no parser classic script has that here yet.
    for part in ["ran parser; Uncaught Error: thrown in parser", "ran inserted; load inserted"] {
        assert!(log.contains(part), "{log}");
    }
}

/// What differs from Chrome, whatever `crossorigin` says: blob: URLs do not reach the image, stylesheet and module
/// loaders. One that starts to match fails the test, so the list cannot go stale.
const GAPS: &[&str] = &[
    "image blob none", "image blob anonymous", "image blob use-credentials",
    "sheet blob none", "sheet blob anonymous", "sheet blob use-credentials",
    "import blob",
];

/// data: and blob: URLs as scripts, sheets, images, fonts, fetch(), XHR and import(), each with every
/// `crossorigin`: what Chrome 148 makes of them (docs/diagnostics/2026-12-21/data_blob_crossorigin_cft148.json).
#[test]
fn data_and_blob_urls_load_with_crossorigin_as_in_chrome() {
    let (mut engine, view) = settled(include_str!("../../../../docs/diagnostics/2026-12-21/data_blob_crossorigin.html"));
    let chrome: serde_json::Value =
        serde_json::from_str(include_str!("../../../../docs/diagnostics/2026-12-21/data_blob_crossorigin_cft148.json")).unwrap();
    let mut differ = Vec::new();
    for (name, want) in chrome["result"].as_object().unwrap() {
        let got = engine.execute_script(view, &format!("result[{name:?}] || 'nothing'")).unwrap();
        let got = got.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&got).to_string();
        if (Some(got.as_str()) == want.as_str()) == GAPS.contains(&name.as_str()) {
            differ.push(format!("{name}: got {got:?}, Chrome {want}"));
        }
    }
    assert!(differ.is_empty(), "{} differ:\n{}", differ.len(), differ.join("\n"));
}
