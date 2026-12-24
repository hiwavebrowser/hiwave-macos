//! Whole pages under a Content Security Policy: what they ask for and what they hear, against Chrome for
//! Testing 148.0.7778.216 on the same pages (tools/parity_oracle/csp_page_log.mjs; the pages and files are
//! csp_page_cases.json and csp_page_files.json, the answers docs/diagnostics/2026-12-21/csp_page_cft148.json).
//!
//! Runs in the engine headless lib suite (gate stage 1).

use super::*;
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

const PAGE: &str = "https://page.test/";

fn json(text: &str) -> Value {
    serde_json::from_str(text).expect("json")
}

/// A stand-in replay proxy: the page, and the files by path on whatever host. Records each URL asked for.
fn serve(case: Value, asked: Arc<Mutex<BTreeSet<String>>>) -> u16 {
    let files = Arc::new(json(include_str!("../../../../tools/parity_oracle/csp_page_files.json")));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let case = Arc::new(case);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let (case, asked, files) = (case.clone(), asked.clone(), files.clone());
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
                let url = head
                    .lines()
                    .filter_map(|line| line.split_once(':'))
                    .find(|(name, _)| name.eq_ignore_ascii_case("x-original-url"))
                    .map(|(_, value)| value.trim().to_string())
                    .unwrap_or_default();
                let (mut status, mut headers, mut body) = ("200 OK", String::new(), String::from("x"));
                if url == PAGE {
                    for (name, value) in case["headers"].as_object().unwrap() {
                        headers += &format!("{name}: {}\r\n", value.as_str().unwrap());
                    }
                    headers += "Content-Type: text/html\r\n";
                    body = case["html"].as_str().unwrap().to_string();
                } else {
                    asked.lock().unwrap().insert(url.clone());
                    headers += "Access-Control-Allow-Origin: *\r\n";
                    let file = &files[Url::parse(&url).map(|u| u.path().to_string()).unwrap_or_default()];
                    for (name, value) in file["headers"].as_object().into_iter().flatten() {
                        headers += &format!("{name}: {}\r\n", value.as_str().unwrap());
                    }
                    if let Some(to) = file["to"].as_str() {
                        status = "302 Found";
                        headers += &format!("Location: {to}\r\n");
                    } else {
                        headers += &format!("Content-Type: {}\r\n", file["type"].as_str().unwrap_or("text/plain"));
                        body = file["body"].as_str().unwrap_or("x").to_string();
                    }
                }
                let reply = format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                let _ = stream.write_all(reply.as_bytes());
            });
        }
    });
    port
}

/// What the page asked for and heard: after 700 ms, or later (a busy machine) once it is `expected`.
fn run(case: &Value, expected: &Value) -> Value {
    let asked = Arc::new(Mutex::new(BTreeSet::new()));
    let port = serve(case.clone(), asked.clone());
    let mut engine = EngineBuilder::new()
        .replay_proxy(Some(Url::parse(&format!("http://127.0.0.1:{port}")).unwrap()))
        .nested_contexts(case["frames"] == true)
        .build()
        .expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, Url::parse(PAGE).unwrap())).expect("load_url");
    let started = std::time::Instant::now();
    let mut look = std::time::Duration::from_millis(700);
    loop {
        while started.elapsed() < look {
            rt.block_on(engine.pump_live(view, 16));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let log = engine.execute_script(view, "JSON.stringify(log.slice().sort())").expect("log");
        let log = log.strip_prefix("String(").and_then(|s| s.strip_suffix(')')).unwrap_or(&log).to_string();
        let log: String = serde_json::from_str(&log).unwrap_or(log);
        let asked: Vec<String> = asked.lock().unwrap().iter().filter(|url| !url.ends_with("/favicon.ico")).cloned().collect();
        let ours = serde_json::json!({ "asked": asked, "log": json(&log) });
        if ours == *expected || look.as_secs() >= 20 {
            return ours;
        }
        look += std::time::Duration::from_millis(300);
    }
}

#[test]
fn pages_ask_for_what_chrome_asks_for() {
    let chrome = json(include_str!("../../../../docs/diagnostics/2026-12-21/csp_page_cft148.json"));
    let cases = json(include_str!("../../../../tools/parity_oracle/csp_page_cases.json"));
    let cases = cases.as_array().unwrap();
    assert!(cases.len() >= 50);
    let mut wrong = Vec::new();
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let ours = run(case, &chrome[name]);
        if ours != chrome[name] {
            wrong.push(format!("{name}:\n  Chrome {}\n  ours   {ours}", chrome[name]));
        }
    }
    assert!(wrong.is_empty(), "{} of {} pages differ from Chrome 148:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

/// The recorded headers and markup (`parse` in csp_fetch_cft148.json): which policies hold for a request made
/// after the load.
#[test]
fn metas_count_as_in_chrome() {
    use rustkit_net::csp::{ElementFetch, FetchDirective};
    let recorded = json(include_str!("../../../../docs/diagnostics/2026-12-21/csp_fetch_cft148.json"));
    let rows: Vec<Value> = recorded["parse"].as_array().unwrap().iter().filter(|row| row[2].as_str().is_some_and(|html| html.contains("meta http-equiv"))).cloned().collect();
    let page = Url::parse("http://page.test/").unwrap();
    let mut wrong = Vec::new();
    for row in rows.iter().filter(|row| row[2].as_str().unwrap().contains("connect-src") && !row[0].as_str().unwrap().starts_with("script: ")) {
        let mut headers = http::HeaderMap::new();
        for (name, value) in row[1].as_object().unwrap() {
            let name = http::HeaderName::from_bytes(name.as_bytes()).unwrap();
            headers.append(name, http::HeaderValue::from_str(value.as_str().unwrap()).unwrap());
        }
        let html = format!("<!doctype html>{}", row[2].as_str().unwrap());
        let document = Document::parse_html_scripted(&html, true).unwrap();
        let csp = page_csp::PageCsp::of_response(&page, &headers, &document);
        let ours: Vec<u8> = ["http://a.test/p", "http://b.test/p"]
            .iter()
            .map(|url| {
                let url = Url::parse(url).unwrap();
                csp.policies().unwrap().check(FetchDirective::Connect, &url, false, &ElementFetch::default()).is_ok() as u8
            })
            .collect();
        if serde_json::json!(ours) != row[3] {
            wrong.push(format!("{}: ours {ours:?}, Chrome {}", row[0], row[3]));
        }
    }
    assert!(rows.len() >= 9, "{} rows", rows.len());
    assert!(wrong.is_empty(), "{} rows differ from Chrome 148:\n{}", wrong.len(), wrong.join("\n"));
}
