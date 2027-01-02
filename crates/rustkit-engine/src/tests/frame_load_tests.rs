//! Which documents an iframe shows, and how its requests go out: the response's `X-Frame-Options` and
//! `frame-ancestors`, the page's `frame-src`, the iframe's `referrerpolicy`. The pages and Chrome for Testing
//! 148.0.7778.216's answers are in tools/parity_oracle/frame_load_cases.json (by frame_page_log.mjs).

use super::*;
use crate::test_server::TcpListener;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

const CASES: &str = include_str!("../../../../tools/parity_oracle/frame_load_cases.json");

/// What frames do not do as Chrome yet, for other reasons than these checks.
const ELSEWHERE: [(&str, &str); 9] = [
    ("response: an error page", "the frame is blank"),
    ("response: no content with DENY", "the frame hears `load`"),
    ("response: the window of a frame that was refused", "a frame without a document has no window"),
    ("response: a file with DENY", "no `load`, as in Chrome, but the frame has no blank document before its first one"),
    ("response: asked again, and not modified (304)", "nothing from a loopback address is kept: rustkit-net's `cache_vary_tests` has it"),
    ("referrer: after a redirect with a policy of its own", "the redirect's `Referrer-Policy` is the HTTP client's to follow"),
    ("page: src, then a meta that refuses, in one script", STRICTER),
    ("page: a frame put in, then a meta that refuses, in one script", STRICTER),
    ("page: another src, then a meta that refuses, in one script", STRICTER),
];
/// Chrome asks the page's policies as they are when `src` is set.
const STRICTER: &str = "the policies are asked when the request goes out, after the script";

/// Serve `routes`, a document each as the case file writes it. Notes each request, with its `Referer`.
fn serve(routes: serde_json::Map<String, serde_json::Value>, seen: Arc<Mutex<Vec<(String, String)>>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let routes = Arc::new(routes);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let (routes, seen) = (routes.clone(), seen.clone());
            std::thread::spawn(move || {
                let (mut head, mut buf) = (Vec::new(), [0u8; 4096]);
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&head).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                let referer = head.lines().filter_map(|l| l.split_once(':')).find(|(n, _)| n.eq_ignore_ascii_case("referer"));
                let referer = referer.map_or("nobody".to_string(), |(_, v)| v.trim().to_string());
                let Some(route) = routes.get(&path) else {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    return;
                };
                seen.lock().unwrap().push((format!("GET {path}"), referer));
                let again = head.to_ascii_lowercase().contains("\r\nif-none-match:");
                let route = Some(&route["again"]).filter(|answer| again && answer.is_object()).unwrap_or(route);
                let body = route.as_str().or_else(|| route["body"].as_str()).unwrap_or_default();
                let mut reply = format!(
                    "HTTP/1.1 {} X\r\nContent-Type: {}\r\nConnection: close\r\n",
                    route["status"].as_u64().unwrap_or(200),
                    route["type"].as_str().unwrap_or("text/html"),
                );
                for (name, value) in route["headers"].as_object().into_iter().flatten() {
                    for value in value.as_array().cloned().unwrap_or_else(|| vec![value.clone()]) {
                        reply.push_str(&format!("{name}: {}\r\n", value.as_str().unwrap()));
                    }
                }
                if !matches!(route["status"].as_u64(), Some(204 | 304)) {
                    reply.push_str(&format!("Content-Length: {}\r\n", body.len()));
                }
                // A header's characters are its bytes, as the recorder's server sends them.
                let mut reply: Vec<u8> = reply.chars().map(|c| c as u8).collect();
                reply.extend_from_slice(format!("\r\n{body}").as_bytes());
                let _ = stream.write_all(&reply);
            });
        }
    });
    port
}

fn strings(value: &serde_json::Value) -> Vec<&str> {
    value.as_array().map_or_else(|| value.as_str().into_iter().collect(), |list| list.iter().filter_map(|v| v.as_str()).collect())
}

#[test]
fn a_frame_shows_what_its_response_and_its_page_allow() {
    let file: serde_json::Value = serde_json::from_str(CASES).unwrap();
    assert_eq!(file["chrome"], "148.0.7778.216");
    let (mut wrong, mut ran) = (Vec::new(), 0);
    for case in file["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        if ELSEWHERE.iter().any(|(elsewhere, _)| *elsewhere == name) {
            continue;
        }
        let path = case["path"].as_str().unwrap_or("/");
        let mut routes = case["routes"].as_object().cloned().unwrap_or_default();
        routes.insert(path.to_string(), case["page"].clone());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let port = serve(routes, seen.clone());
        let config = EngineConfig { nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() };
        let mut engine = Engine::new(config).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
        let url = Url::parse(&format!("http://127.0.0.1:{port}{path}")).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(engine.load_url(view, url)).expect("load_url");
        let turns = |engine: &mut Engine| {
            for _ in 0..10 {
                rt.block_on(engine.pump_live(view, 20));
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        turns(&mut engine);
        for run in strings(&case["run"]) {
            std::thread::sleep(std::time::Duration::from_millis(case["pause"].as_u64().unwrap_or(0)));
            engine.execute_script(view, run).expect("run");
            turns(&mut engine);
        }
        let got = engine.execute_script(view, &format!("String({})", case["read"].as_str().unwrap())).unwrap_or_else(|e| format!("threw {e}"));
        let got = got.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&got).to_string();
        let asked: Vec<String> = seen.lock().unwrap().iter().map(|(request, referer)| {
            let referer = referer.replace(&port.to_string(), "PORT");
            if case["referers"] == true { format!("{request} from {referer}") } else { request.clone() }
        }).collect();
        let (want, want_asked) = (case["expect"].as_str().unwrap(), strings(&case["seen"]));
        if got != want || (!want_asked.is_empty() && asked != want_asked) {
            wrong.push(format!("{name}\n  chrome {want} {want_asked:?}\n  ours   {got} {asked:?}"));
        }
        ran += 1;
    }
    assert!(ran >= 101, "the file has its cases ({ran})");
    assert!(wrong.is_empty(), "{} of {ran} differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn a_page_whose_bindings_are_gone_lets_no_frame_load() {
    let mut engine = Engine::new(EngineConfig { nested_contexts: true, ..EngineConfig::default() }).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    engine.load_html(view, "<p>x").expect("load_html");
    let target = Url::parse("http://a.test/").unwrap();
    assert!(engine.frame_src(view).allows(&target, false));
    engine.views.get_mut(&view).unwrap().doc.script_retired = true;
    assert!(!engine.frame_src(view).allows(&target, false));
}
