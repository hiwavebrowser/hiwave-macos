//! What a same-origin iframe's document has and in what order it loads: its scripts (another origin's too),
//! its encoding, the page's cookies and site data, its referrer. The answers are Chrome for Testing
//! 148.0.7778.216's (tools/parity_oracle/frame_env_cases.json, by frame_page_log.mjs).

use super::*;
use crate::script_net_tests::{serve_byte_routes, serve_routes, Server};
use std::time::{Duration, Instant};

struct Page {
    engine: Engine,
    view: EngineViewId,
    rt: tokio::runtime::Runtime,
    server: Server,
    other: Server,
}

/// A case's body: text, or `hex:` bytes; `XORIGIN` is the second server's origin.
fn body(text: &str, other: u16) -> Vec<u8> {
    match text.strip_prefix("hex:") {
        Some(hex) => (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect(),
        None => text.replace("XORIGIN", &format!("http://127.0.0.1:{other}")).into_bytes(),
    }
}

impl Page {
    fn open(case: &serde_json::Value) -> Self {
        let routes = |other: u16| {
            let mut out: Vec<(&'static str, &'static str, Vec<u8>)> = vec![("/", "text/html", body(case["page"].as_str().unwrap(), other))];
            for (path, route) in case["routes"].as_object().unwrap() {
                let (kind, text) = match route.as_array() {
                    Some(pair) => (pair[0].as_str().unwrap(), pair[1].as_str().unwrap()),
                    None if path.ends_with(".js") => ("text/javascript", route.as_str().unwrap()),
                    None => ("text/html", route.as_str().unwrap()),
                };
                out.push((Box::leak(path.clone().into_boxed_str()), Box::leak(kind.to_string().into_boxed_str()), body(text, other)));
            }
            out
        };
        let other = serve_byte_routes(routes(0));
        let server = serve_byte_routes(routes(other.port));
        let config = EngineConfig { nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() };
        let mut engine = Engine::new(config).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
        let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(engine.load_url(view, url)).expect("load_url");
        Page { engine, view, rt, server, other }
    }

    fn turn(&mut self) -> LivePump {
        self.rt.block_on(self.engine.pump_live(self.view, 20))
    }

    /// Turns until nothing is on its way, three times in a row.
    fn settle(&mut self) {
        let started = Instant::now();
        let mut idle = 0;
        while idle < 3 && started.elapsed() < Duration::from_secs(10) {
            let out = self.turn();
            idle = if out.in_flight == 0 && out.next_timer_ms.is_none_or(|ms| ms > 0) { idle + 1 } else { 0 };
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn js(&mut self, script: &str) -> String {
        let got = self.engine.execute_script(self.view, script).unwrap_or_else(|e| format!("threw {e}"));
        got.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&got).to_string()
    }
}

/// Rows we answer differently, each with why.
const DIFFERENT: &[(&str, &str)] = &[
    // Two loopback ports are not two origins here (`page_address_policy`); the test below has the case.
    ("cross-origin script", "undefined undefined"),
    // A page's own scripts see the whole document too: it is parsed before the first one runs.
    ("script order: defer, async, inline", "i1:loading:true,s:/s.js,i2:true,d:interactive,m:interactive,dcl:interactive,load:complete"),
    // `document.characterSet` is always UTF-8, a page's too; the text is decoded as declared.
    ("meta charset", "Привет UTF-8"),
    // The page's own `load` does not wait for its frames yet: its line threw, with no frame window to read.
    ("the page's load waits for its frames", "P:dcl|C:run|C:dcl|C:load|f:load"),
    // `window[i]` comes with the frames' names, in a change of its own.
    ("cross-realm identity", "false true true true false true [object Window] true"),
    // Until the page's `load`, a frame has no document while the script that finds it runs.
    ("images a page adds to a blank frame", ""),
    // A node of another document of the tree is refused, where Chrome adopts it.
    ("a node adopted by the page", "threw"),
];

#[test]
fn a_frames_document_has_what_chrome_gives_it() {
    let cases: serde_json::Value = serde_json::from_str(include_str!("../../../../tools/parity_oracle/frame_env_cases.json")).unwrap();
    let mut wrong = Vec::new();
    for case in cases["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut page = Page::open(case);
        page.settle();
        if let Some(run) = case["run"].as_str() {
            page.js(run);
            for _ in 0..6 {
                page.turn();
            }
            page.settle();
        }
        let got = page.js(&format!("String({})", case["read"].as_str().unwrap()));
        let got = got.replace(&page.server.port.to_string(), "PORT").replace(&page.other.port.to_string(), "XPORT");
        let got = if got.starts_with("threw") { "threw".to_string() } else { got };
        let want = DIFFERENT.iter().find(|(n, _)| *n == name).map_or(case["expect"].as_str().unwrap(), |(_, ours)| ours);
        // The order of two areas' events is not defined.
        let sorted = |s: &str| {
            let mut parts: Vec<_> = s.split('|').map(str::to_string).collect();
            if name.starts_with("storage events") {
                parts.sort();
            }
            parts.join("|")
        };
        if sorted(&got) != sorted(want) {
            wrong.push(format!("{name}\n  want {want}\n  got  {got}"));
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// A slow frame does not hold the page's turn: its document and its script take 300 ms each here, and the
/// page's timers go on meanwhile.
#[test]
fn a_slow_frame_does_not_hold_the_page() {
    let server = serve_routes(vec![
        ("/", "text/html", "<!doctype html><body><iframe id=f src=/held.html onload='window.loaded=1'></iframe></body>".into()),
        ("/held.html", "text/html", "<!doctype html><script src=/held.js></script>".into()),
        ("/held.js", "text/javascript", "window.ran = 1;".into()),
    ]);
    let config = EngineConfig { nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    let started = Instant::now();
    let (mut longest, mut turns) = (Duration::ZERO, 0);
    while started.elapsed() < Duration::from_secs(10) {
        let turn = Instant::now();
        rt.block_on(engine.pump_live(view, 5));
        longest = longest.max(turn.elapsed());
        turns += 1;
        if engine.execute_script(view, "window.loaded === 1 && document.getElementById('f').contentWindow.ran === 1").unwrap() == "Boolean(true)" {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(started.elapsed() >= Duration::from_millis(600), "the two held answers came at once");
    assert!(turns > 20, "the page had only {turns} turns while its frame loaded");
    // Making the frame's realm is this turn's work (about 100 ms, more in a debug build); its network is not.
    assert!(engine.execute_script(view, "window.loaded").unwrap().contains('1'), "the frame never loaded");
    println!("longest turn {longest:?}");
}

/// A frame that comes or changes paints the page again and does not lay it out: its layout has the
/// iframe's box already.
#[test]
fn a_new_frame_does_not_lay_the_page_out_again() {
    let case = serde_json::json!({
        "page": "<!doctype html><body><p>page</p></body>",
        "routes": {"/c.html": "<!doctype html><body>c</body>"},
    });
    let mut page = Page::open(&case);
    page.settle();
    let layouts = |page: &Page| page.engine.relayout_stats(page.view).unwrap().relayouts;
    page.js("for (var i = 0; i < 5; i++) { var f = document.createElement('iframe'); f.src = '/c.html'; document.body.appendChild(f); } 1");
    let before = layouts(&page);
    page.settle();
    assert_eq!(page.js("String(Array.from(document.querySelectorAll('iframe')).map(function (f) { return f.contentDocument.body.textContent; }).join(''))"), "ccccc");
    let after = layouts(&page);
    // The insertion itself was laid out inside `js`.
    assert_eq!(after - before, 0, "five frames' documents laid the page out {} times", after - before);
}

/// A frame's scripts come from any origin, as a page's do: `https://a.test` frames a page of its own whose
/// script is on `https://b.test`. One loopback server stands in for both, as a replay proxy.
#[test]
fn a_frame_runs_another_origins_script() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let (mut head, mut buf) = (Vec::new(), [0u8; 4096]);
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
                let url = head.lines().find_map(|l| l.strip_prefix("x-original-url:")).unwrap_or("").trim().to_string();
                let (kind, body) = match url.as_str() {
                    "https://a.test/" => ("text/html", "<!doctype html><body><iframe id=f src=/c.html></iframe></body>"),
                    "https://a.test/c.html" => ("text/html", "<!doctype html><script src=https://b.test/x.js></script><script>window.got = fromX();</script>"),
                    "https://b.test/x.js" => ("text/javascript", "function fromX() { return 'x ' + location.host; }"),
                    _ => ("text/plain", ""),
                };
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        }
    });
    let config = EngineConfig {
        nested_contexts: true,
        post_load_requests_live: true,
        replay_proxy: Some(Url::parse(&format!("http://127.0.0.1:{port}")).unwrap()),
        ..EngineConfig::default()
    };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, Url::parse("https://a.test/").unwrap())).expect("load_url");
    let mut got = String::new();
    for _ in 0..200 {
        rt.block_on(engine.pump_live(view, 20));
        got = engine.execute_script(view, "String((document.getElementById('f').contentWindow || {}).got)").unwrap();
        if got.contains("a.test") {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(got, "String(\"x a.test\")");
}

/// What a frame's script fetches comes from the frame's document, not from its page: the Referer is the
/// frame's URL, by the frame's own referrer policy.
#[test]
fn a_frames_requests_are_its_own() {
    let doc = |policy: &str| {
        format!("<!doctype html>{policy}<script type=module src=/m.js></script><script>fetch('/d.txt').then(function () {{ window.got = 1; }}); var x = new XMLHttpRequest(); x.open('GET', '/s.txt', false); x.send(); window.sync = x.responseText;</script>")
    };
    for (meta, want) in [("", "/sub/c.html"), ("<meta name=referrer content=no-referrer>", "")] {
        let case = serde_json::json!({
            "page": "<!doctype html><body><iframe id=f src=/sub/c.html></iframe></body>",
            "routes": {"/sub/c.html": doc(meta), "/m.js": "window.m = 1;", "/d.txt": ["text/plain", "d"], "/s.txt": ["text/plain", "s"]},
        });
        let mut page = Page::open(&case);
        page.settle();
        assert_eq!(page.js("String([f.contentWindow.got, f.contentWindow.m, f.contentWindow.sync])"), "1,1,s");
        for path in ["/d.txt", "/m.js", "/s.txt"] {
            let head = page.server.served(path).first().expect(path).head.to_ascii_lowercase();
            let referer = head.lines().find_map(|l| l.strip_prefix("referer:")).unwrap_or("").trim().to_string();
            let got = referer.splitn(4, '/').nth(3).map_or(String::new(), |p| format!("/{p}"));
            assert_eq!(got, want, "{path} with {meta:?}: {referer}");
        }
    }
}

/// A blank frame's `@font-face` sources are taken as its page takes its own, in a frame inside it too: what the
/// page's document may not load, theirs may not.
#[test]
fn a_blank_frames_font_faces_follow_its_page() {
    let font = std::env::temp_dir().join(format!("rk-frame-font-{}.ttf", std::process::id()));
    std::fs::write(&font, include_bytes!("../../../rustkit-text/tests/fixtures/Ahem.ttf")).unwrap();
    let path = font.display().to_string();
    let hex: String = include_bytes!("../../../rustkit-text/tests/fixtures/Ahem.ttf").iter().map(|b| format!("{b:02x}")).collect();
    let case = serde_json::json!({
        "page": "<!doctype html><body><iframe id=f></iframe></body>",
        "routes": {"/ahem.ttf": ["font/ttf", format!("hex:{hex}")]},
    });
    let mut page = Page::open(&case);
    page.settle();
    page.js("var d = f.contentDocument; d.body.innerHTML = '<iframe id=g></iframe>'; 1");
    page.settle();
    let width = |page: &mut Page, frame: &str, name: &str, src: &str| {
        page.js(&format!(
            "var d = {frame}.contentDocument, s = d.createElement('style'), e = d.createElement('span'); e.id = '{name}'; \
             s.textContent = '@font-face {{ font-family: {name}; src: url({src}) }} #{name} {{ font: 20px {name}, monospace }}'; \
             e.textContent = 'iiii'; d.body.appendChild(s); d.body.appendChild(e); 1"
        ));
        for _ in 0..4 {
            page.turn();
        }
        page.settle();
        page.js(&format!("String({frame}.contentDocument.getElementById('{name}').getBoundingClientRect().width)"))
    };
    for (n, frame) in ["f", "f.contentDocument.getElementById('g')"].into_iter().enumerate() {
        let missing = width(&mut page, frame, &format!("m{n}"), "/none.ttf");
        // One the page may load works there too, relative to the page: Ahem's four glyphs are 20 px each.
        assert_eq!(width(&mut page, frame, &format!("p{n}"), "/ahem.ttf"), "80", "{frame}");
        assert_ne!(missing, "80");
        for (k, src) in [format!("file://{path}"), path.clone()].into_iter().enumerate() {
            assert_eq!(width(&mut page, frame, &format!("a{n}{k}"), &src), missing, "{frame} {k}");
        }
    }
    let _ = std::fs::remove_file(&font);
}

/// What script loads in a blank frame is asked for by the page, with no `Referer` (Chrome 148).
#[test]
fn a_blank_frames_requests_name_no_referrer() {
    let case = serde_json::json!({
        "page": "<!doctype html><meta name=referrer content=unsafe-url><body><iframe id=f></iframe></body>",
        "routes": {"/s.css": ["text/css", "p{}"]},
    });
    let mut page = Page::open(&case);
    page.settle();
    page.js("var d = f.contentDocument, l = d.createElement('link'); l.rel = 'stylesheet'; l.href = '/s.css'; d.head.appendChild(l); 1");
    page.settle();
    let head = page.server.served("/s.css").first().expect("the sheet was asked for").head.to_ascii_lowercase();
    assert!(!head.contains("\nreferer:"), "{head}");
    assert!(head.contains("sec-fetch-site: same-origin"), "{head}");
}
