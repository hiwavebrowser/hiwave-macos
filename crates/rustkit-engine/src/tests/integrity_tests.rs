//! Subresource integrity, as Chrome for Testing 148.0.7778.216 enforces it on the same page
//! (docs/diagnostics/2026-12-21/sri.html, sri_cft148.json, sri_probe.mjs): which scripts run, which sheets
//! apply, which fetches resolve, and the event each element hears.
//!
//! Two origins through a stand-in replay proxy, as in `script_crossorigin_mode_tests`.

use super::*;
use std::collections::BTreeMap;
use std::io::{Read, Write};

const A: &str = "https://a.test";
const B: &str = "https://b.test";
const FIXTURE: &str = include_str!("../../../../docs/diagnostics/2026-12-21/sri.html");
const CHROME: &str = include_str!("../../../../docs/diagnostics/2026-12-21/sri_cft148.json");
const JS: &str = "ran(document.currentScript.id);\n";
const JS_SHA256: &str = "sha256-kdIQi2g0jWN4ghWuOtbjFYTWuwfD69tvJQ4vFiKcijo=";

fn answer(url: &Url, page: &str, head: bool) -> Vec<u8> {
    let q: BTreeMap<String, String> = url.query_pairs().into_owned().collect();
    let has = |name: &str| q.contains_key(name);
    let cors = if has("cors") { "access-control-allow-origin: *\r\n" } else { "" };
    if let Some(to) = q.get("redir") {
        let to = if to == "A" { A } else { B };
        let cors_query = if has("cors") { "&cors=1" } else { "" };
        let location = format!("{to}{}?id={}{cors_query}", url.path(), q["id"]);
        return format!("HTTP/1.1 302 Found\r\n{cors}location: {location}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
            .into_bytes();
    }
    let (kind, body) = match url.path() {
        "/js" => ("text/javascript", JS.to_string()),
        "/mod" => ("text/javascript", "ran(new URL(import.meta.url).searchParams.get('id'));\n".to_string()),
        "/css" => ("text/css", ".probe { color: rgb(1, 2, 3); }\n".to_string()),
        "/frame" => (
            "text/html",
            format!(
                "<!doctype html><script>parent.framed = []; function ran(id) {{ parent.framed.push(id); }}</script>\
                 <script src=\"/framed?good\" integrity=\"sha256-Oi+LfPsPIYtSJ+H5E33GhzwuHNPfwOqRHVkZKwzvo+Q=\"></script>\
                 <script src=\"/framed?bad\" integrity=\"{JS_SHA256}\"></script>"
            ),
        ),
        "/framed" => ("text/javascript", "ran('framed');\n".to_string()),
        _ => ("text/html; charset=utf-8", page.to_string()),
    };
    let body = if has("empty") { String::new() } else { format!("{}{body}", if has("bom") { "\u{feff}" } else { "" }) };
    let status = q.get("status").map_or("200", String::as_str);
    let mut out = format!(
        "HTTP/1.1 {status} X\r\n{cors}content-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    if !head {
        out.push_str(&body);
    }
    out.into_bytes()
}

fn serve(page: String) -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let page = page.clone();
            std::thread::spawn(move || {
                let (mut head, mut buf) = (Vec::new(), [0u8; 4096]);
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&head).to_string();
                let asked = head
                    .lines()
                    .find_map(|l| l.split_once(':').filter(|(n, _)| n.eq_ignore_ascii_case("x-original-url")))
                    .and_then(|(_, v)| Url::parse(v.trim()).ok());
                let Some(asked) = asked else { return };
                let _ = stream.write_all(&answer(&asked, &page, head.starts_with("HEAD ")));
            });
        }
    });
    port
}

fn load(page: String) -> (Engine, EngineViewId) {
    let proxy = Url::parse(&format!("http://127.0.0.1:{}", serve(page))).unwrap();
    let config = EngineConfig { replay_proxy: Some(proxy), nested_contexts: true, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, Url::parse(&format!("{A}/")).unwrap())).expect("loads");
    for _ in 0..40 {
        rt.block_on(engine.pump_live(view, 25));
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    (engine, view)
}

fn read(engine: &mut Engine, view: EngineViewId, expr: &str) -> String {
    let read = engine.execute_script(view, expr).unwrap();
    read.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&read).replace("\\\"", "\"")
}

/// What this page shows that is not integrity: an HTTP error's `error` event at a parser script, content coding,
/// the sheet object of a link CORS refused, and the script and module preloads, which are not fetched here.
const NOT_JUDGED: [&str; 7] =
    ["c-404", "c-gzip", "s-cors-refused", "p-script-good", "p-script-bad", "mp-good", "mp-bad"];

/// `load` at a script of the markup is not judged here either, nor `link.sheet`, which is an object here for every
/// stylesheet link, loaded or not; that a refused sheet styles nothing has its own test below.
fn judged(results: &serde_json::Value) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    for (id, notes) in results.as_object().unwrap() {
        if NOT_JUDGED.contains(&id.as_str()) {
            continue;
        }
        let markup_script = ["c-", "x-", "k-", "m-", "mm-", "mi-"].iter().any(|p| id.starts_with(p));
        let mut notes: Vec<String> = notes.as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect();
        notes.retain(|n| !(markup_script && n == "load") && n != "sheet" && n != "no sheet");
        notes.sort();
        out.insert(id.clone(), notes);
    }
    out.retain(|_, notes| !notes.is_empty());
    out
}

#[test]
fn integrity_is_enforced_as_in_chrome() {
    let (mut engine, view) = load(FIXTURE.replace("{{B}}", B));
    let got: serde_json::Value = serde_json::from_str(&read(&mut engine, view, "JSON.stringify(results())")).unwrap();
    let chrome: serde_json::Value = serde_json::from_str(CHROME).unwrap();
    let (got, want) = (judged(&got), judged(&chrome["results"]));
    assert!(want.len() > 100, "{}", want.len());
    let ids: std::collections::BTreeSet<&String> = got.keys().chain(want.keys()).collect();
    let differ: Vec<String> = ids
        .into_iter()
        .filter(|id| got.get(*id) != want.get(*id))
        .map(|id| format!("{id}: {:?}, Chrome {:?}", got.get(id), want.get(id)))
        .collect();
    assert!(differ.is_empty(), "{} differ:\n{}", differ.len(), differ.join("\n"));
}

/// A sheet that fails its check styles nothing, and one asked for with `crossorigin` that passes shows its rules.
#[test]
fn a_refused_sheet_styles_nothing_and_an_allowed_cors_sheet_is_readable() {
    let good = "sha256-WKDcCospgBqDQ2MoqZm0ZsHJKY62vzE01E1tJPL6dzk=";
    let color = "getComputedStyle(document.querySelector('.probe')).color";
    let page = |href: &str, integrity: &str| {
        format!("<!doctype html><link rel=stylesheet href=\"{href}\" integrity=\"{integrity}\" crossorigin><p class=probe>x</p>")
    };
    let (mut engine, view) = load(page("https://b.test/css?id=1&cors=1", JS_SHA256));
    assert_eq!(read(&mut engine, view, color), "rgb(0, 0, 0)");
    let (mut engine, view) = load(page("https://b.test/css?id=1&cors=1", good));
    assert_eq!(read(&mut engine, view, color), "rgb(1, 2, 3)");
    assert_eq!(read(&mut engine, view, "String(document.styleSheets[0].cssRules.length)"), "1");
}

#[test]
fn a_frames_scripts_are_checked_too() {
    let (mut engine, view) = load("<!doctype html><iframe src=\"/frame\"></iframe>".into());
    assert_eq!(read(&mut engine, view, "JSON.stringify(window.framed)"), "[\"framed\"]");
}
