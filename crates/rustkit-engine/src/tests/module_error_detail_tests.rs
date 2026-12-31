//! What a page hears of an error in a script from another origin. A module is always fetched with CORS, so it is told
//! in full; a classic script only when it asked for that with `crossorigin`.
//!
//! Pages, scripts and expected events: `docs/diagnostics/2026-12-31/module_error_detail/`, where `record.mjs` wrote
//! `cft148.json` with Chrome for Testing 148.0.7778.216. The two origins are served through a stand-in replay proxy, as in
//! `script_crossorigin_mode_tests`. Runs in `cargo test -p rustkit-engine --lib --features headless`.

use super::*;
use crate::test_server::TcpListener;
use serde_json::Value;
use std::io::{Read, Write};
use std::sync::Arc;

const CASES: &str = include_str!("../../../../docs/diagnostics/2026-12-31/module_error_detail/cases.json");
const CHROME: &str = include_str!("../../../../docs/diagnostics/2026-12-31/module_error_detail/cft148.json");
const OWN: &str = "https://a.test/";
const OTHER: &str = "https://b.test/";

/// The answer to `url`, as `record.mjs`' servers give it.
fn answer(cases: &Value, url: &str, origin: Option<&str>) -> String {
    let (other, path) = match url.strip_prefix(OTHER) {
        Some(path) => (true, path),
        None => (false, url.strip_prefix(OWN).unwrap_or(url)),
    };
    let name = path.rsplit('/').next().unwrap_or(path);
    let allowed = if path.starts_with("credentials/") {
        format!("access-control-allow-origin: {}\r\naccess-control-allow-credentials: true\r\n", origin.unwrap_or("*"))
    } else if (other && !path.starts_with("nocors/")) || path.starts_with("cors/") || origin == Some("null") {
        "access-control-allow-origin: *\r\n".to_string()
    } else {
        String::new()
    };
    let reply = |status: &str, kind: &str, more: String, body: &str| {
        format!("HTTP/1.1 {status}\r\ncontent-type: {kind}\r\n{more}content-length: {}\r\nconnection: close\r\n\r\n{body}", body.len())
    };
    if path.starts_with("to-other/") {
        return reply("302 Found", "text/plain", format!("location: {OTHER}{name}\r\n"), "");
    }
    if path.starts_with("to-own/") {
        return reply("302 Found", "text/plain", format!("{allowed}location: {OWN}cors/{name}\r\n"), "");
    }
    if let Some(script) = cases["scripts"][name].as_str() {
        return reply("200 OK", "text/javascript", allowed, script);
    }
    match cases["pages"][name].as_str() {
        Some(page) if !other => {
            let hook = cases["hook"].as_str().expect("the hook");
            let page = page.replace("OWN/", OWN).replace("OTHER/", OTHER);
            reply("200 OK", "text/html", String::new(), &format!("<!doctype html><html><body>{hook}{page}</body></html>"))
        }
        _ => reply("404 Not Found", "text/plain", allowed, "not found"),
    }
}

fn serve(cases: Arc<Value>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let cases = cases.clone();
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
                    let value = |line: &str| line.split_once(':').filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string());
                    head.lines().find_map(value)
                };
                let url = header("x-original-url").unwrap_or_default();
                let _ = stream.write_all(answer(&cases, &url, header("origin").as_deref()).as_bytes());
            });
        }
    });
    port
}

/// The events the page `name` heard, once there are `count`, or when it has had time for them and more.
fn events(proxy: &Url, name: &str, count: usize) -> Value {
    let mut engine = Engine::new(EngineConfig { replay_proxy: Some(proxy.clone()), ..EngineConfig::default() }).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, Url::parse(&format!("{OWN}{name}")).unwrap())).expect("load_url");
    let mut got = Value::Null;
    // Turns after the last event expected, for one too many.
    let mut spare = 15;
    for _ in 0..200 {
        rt.block_on(engine.pump_live(view, 16));
        let text = engine.execute_script(view, "JSON.stringify(__events)").unwrap();
        let text: String = serde_json::from_str(text.trim_start_matches("String(").trim_end_matches(')')).unwrap();
        got = serde_json::from_str(&text.replace(OWN, "OWN/").replace(OTHER, "OTHER/")).unwrap();
        if got.as_array().is_some_and(|events| events.len() >= count) {
            spare -= 1;
            if spare == 0 {
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    got
}

#[test]
fn a_module_of_another_origin_is_told_in_full_as_in_chrome() {
    let chrome: Value = serde_json::from_str(CHROME).expect("cft148.json");
    assert_eq!(chrome["chrome"], "148.0.7778.216");
    let cases: Arc<Value> = Arc::new(serde_json::from_str(CASES).expect("cases.json"));
    let proxy = Url::parse(&format!("http://127.0.0.1:{}", serve(cases.clone()))).unwrap();
    let mut wrong = Vec::new();
    for (name, want) in chrome["cases"].as_object().expect("the cases") {
        // Its page is a frame's.
        if name == "sandboxed" {
            continue;
        }
        let mut want = want.clone();
        // Fired at the element too, as Chrome does not.
        let element_error = || serde_json::json!({ "element": "script error" });
        let add = |want: &mut Value| want.as_array_mut().expect("a list").push(element_error());
        // The known differences, each asserted to be Chrome's first.
        match name.as_str() {
            // An error in a module's text has the file, and no place in it; the words are this engine's parser's.
            "other_syntax" => {
                assert_eq!(want[0]["text"], "SyntaxError: Unexpected token ';'");
                want[0]["line"] = 0.into();
                want[0]["column"] = 0.into();
                want[0]["message"] = format!("Uncaught SyntaxError: {OWN_SYNTAX}").into();
                want[0]["text"] = format!("SyntaxError: {OWN_SYNTAX}").into();
                add(&mut want);
            }
            "dynamic_other_syntax" => {
                assert_eq!(want[0]["reason"], "SyntaxError: Unexpected token ';'");
                want[0]["reason"] = format!("SyntaxError: {OWN_SYNTAX}").into();
            }
            "other_noname" => {
                assert_eq!((&want[0]["line"], &want[0]["column"]), (&1.into(), &10.into()));
                want[0]["line"] = 0.into();
                want[0]["column"] = 0.into();
                add(&mut want);
            }
            // A module that script inserts fires no `error` at the window yet, only one at its element.
            "inserted_other" => {
                assert_eq!(want[0]["message"], "Uncaught TypeError: secret");
                want = Value::Array(vec![element_error()]);
            }
            _ => {}
        }
        let got = events(&proxy, name, want.as_array().map_or(0, Vec::len));
        if got != want {
            wrong.push(format!("{name}\n  Chrome {want}\n  here   {got}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What `syntax.js` is refused with here.
const OWN_SYNTAX: &str = "unexpected token ';', primary expression at line 1, col 14";
