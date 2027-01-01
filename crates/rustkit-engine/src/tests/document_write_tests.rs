//! `document.write` while the page is parsed (#1317): every page of a recording of Chrome for Testing 148.0.7778.216, with
//! its scripts from a server of the test's own. `docs/design/DOCUMENT_WRITE.md` says how it works and what differs.

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use url::Url;

use crate::{Engine, EngineConfig, EngineViewId, ScriptOutcome};
use rustkit_viewhost::Bounds;

const RECORDING: &str = include_str!("../../../../docs/diagnostics/2026-12-31/document_write/cft148.json");

/// What differs from Chrome, and why. One that starts to match fails the test, so that the list stays true.
const GAPS: &[(&str, &str)] = &[
    ("from an async script", "async scripts run after the others here"),
    ("from an inserted external script", "inserted scripts run after those of the page here"),
    ("written defer and async", "async scripts hold DOMContentLoaded back here"),
    ("something was put behind the script", "what was appended before the write stands behind the page's rest"),
    ("held scripts are put into the page", "what a script appends stands behind the page's rest"),
    ("live collections", "collections are not live here, written to or not"),
    ("a syntax error", "the message is without the name of the method"),
    ("an image and a link", "a link's and an image's own events come after the load here"),
    ("a stylesheet holds back an inline script", "Chrome stops at a stylesheet in the body, here the script behind it waits"),
    ("a custom element", "its callbacks come when the text is read up to the next script"),
    ("a frame", "`srcdoc` is not loaded here, and a frame's window is there once the script is over"),
    ("prefers the base", "Chrome also fetches a wrong address, looking ahead from the one the page then changes"),
    ("a constructor that writes", "the element is there before its constructor runs, which may write then"),
    ("a timer while a script is out", DOCUMENT_IS_PARSED),
    ("a listener of DOMContentLoaded", DOCUMENT_IS_PARSED),
    ("a listener of load", DOCUMENT_IS_PARSED),
    ("after the load", DOCUMENT_IS_PARSED),
    ("open after the load", DOCUMENT_IS_PARSED),
];
/// Pages of which one part differs, `log`, `tree` or `asked`. The other two are as recorded, and a tree has the same tags and
/// texts in another order.
const PARTS: &[(&str, &str, &str)] = &[
    ("the element that holds scripts is put back", "tree", "what a script appends stands behind the page's rest"),
];
/// The page's scripts are fetched ahead here too, and given up when the parser passes them: it is a matter of time whether the
/// server has seen such a request. Chrome has always asked, once for each file. With each page: how often a file may be asked for
/// here. That is twice where a script puts the held one in after all: its first request was given up, and it is asked for again.
const GIVEN_UP: &[(&str, usize)] = &[
    ("a written template that no end tag closes", 1),
    ("a module of the page in a written template", 1),
    ("an open element that was taken out holds scripts", 1),
    ("the element that holds scripts is put back", 2),
    ("the element that holds scripts is put back by a deferred script", 2),
];
const DOCUMENT_IS_PARSED: &str = "a write that opens a new document is not there yet";

/// What each page is before its own text: `log`, and a mark the recorded tree starts at.
const BEFORE: &str = "<!doctype html><script>var L = []; function log(x) { L.push(String(x)) } function done() {}</script><!--start-->";

pub(crate) struct Served {
    pub(crate) engine: Engine,
    pub(crate) view: EngineViewId,
    asked: Asked,
}

/// Path and `Referer` of each request but the page's.
type Asked = Arc<Mutex<Vec<(String, Option<String>)>>>;

/// `files`: the text of a script by the last part of its path. `?n` holds an answer back for n ms; another path is a 404.
fn serve(page: String, files: Vec<(String, String)>) -> (u16, Asked) {
    let listener = crate::test_server::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Asked::default();
    let (seen, shared) = (asked.clone(), Arc::new((page, files)));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let (seen, shared) = (seen.clone(), shared.clone());
            std::thread::spawn(move || {
                let (mut request, mut buf) = (Vec::new(), [0u8; 2048]);
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&request).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                let (name, wait) = path.split_once('?').unwrap_or((&path, "0"));
                let name = name.rsplit('/').next().unwrap_or_default();
                let file = shared.1.iter().find(|(n, _)| n == name).map(|(_, text)| text.as_str());
                let (status, ty, body) = match (name, file) {
                    ("page", _) => ("200 OK", "text/html; charset=utf-8", shared.0.as_str()),
                    ("s.css", _) => ("200 OK", "text/css", "#w{color:rgb(4,5,6)}"),
                    (_, Some(text)) => ("200 OK", "text/javascript", text),
                    _ => ("404 Not Found", "text/plain", ""),
                };
                if name != "page" {
                    let referrer = head.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("referer: ").map(str::to_string));
                    seen.lock().unwrap().push((path.clone(), referrer));
                }
                std::thread::sleep(Duration::from_millis(wait.parse().unwrap_or(0)));
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: {ty}\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    (port, asked)
}

/// Loads `page` and lets its timers run for a while.
pub(crate) fn load(page: &str, files: &[(&str, &str)]) -> Served {
    let files = files.iter().map(|(n, t)| (n.to_string(), t.to_string())).collect();
    load_with(page, files, 8, EngineConfig::default())
}

fn load_with(page: &str, files: Vec<(String, String)>, turns: usize, config: EngineConfig) -> Served {
    let (port, asked) = serve(format!("{BEFORE}{page}"), files);
    let mut engine = Engine::new(EngineConfig { nested_contexts: true, ..config }).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, Url::parse(&format!("http://127.0.0.1:{port}/c/page")).unwrap())).expect("loads");
    for _ in 0..turns {
        rt.block_on(engine.pump_live(view, 25));
        std::thread::sleep(Duration::from_millis(25));
    }
    Served { engine, view, asked }
}

impl Served {
    /// The value of `script`, as JSON.
    pub(crate) fn json(&mut self, script: &str) -> Value {
        let answer = self.engine.execute_script(self.view, &format!("encodeURIComponent(JSON.stringify({script}))")).expect("script runs");
        let text = answer.strip_prefix("String(\"").and_then(|rest| rest.strip_suffix("\")")).unwrap_or(&answer);
        let pair = format!("v={text}");
        let (_, text) = url::form_urlencoded::parse(pair.as_bytes()).next().expect("a value");
        serde_json::from_str(&text).unwrap_or(Value::String(text.into_owned()))
    }

    pub(crate) fn log(&mut self) -> String {
        let log = self.json("L");
        log.as_array().map(|log| log.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ; ")).unwrap_or_default()
    }

    fn tree(&mut self) -> String {
        let tree = self.json("document.documentElement ? document.documentElement.outerHTML : ''");
        let tree = tree.as_str().unwrap_or_default();
        tree.split_once("<!--start-->").map(|(_, rest)| format!("…{rest}")).unwrap_or_else(|| tree.to_string())
    }

    fn asked(&self) -> Vec<String> {
        let mut asked: Vec<_> = self.asked.lock().unwrap().iter().map(|(path, _)| path.clone()).collect();
        asked.sort();
        asked
    }
}

fn strings(list: &Value) -> Vec<String> {
    list.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

fn recorded_pages(part: usize, parts: usize) {
    let recording: Value = serde_json::from_str(RECORDING).unwrap();
    let files: Vec<(String, String)> =
        recording["files"].as_object().unwrap().iter().map(|(n, t)| (n.clone(), t.as_str().unwrap().to_string())).collect();
    let pages = recording["pages"].as_array().unwrap();
    assert!(pages.len() > 60, "the recording has its pages");
    let mut wrong = Vec::new();
    for page in pages.iter().skip(part).step_by(parts) {
        let (name, Some(markup)) = (page["name"].as_str().unwrap(), page["page"].as_str()) else { continue };
        // One page writes 20,000 times: a slow machine is to run it to its end too.
        let config = EngineConfig { script_budget_ms: 60_000, ..EngineConfig::default() };
        let mut ours = load_with(markup, files.clone(), if markup.contains("setTimeout") { 24 } else { 4 }, config);
        let mut theirs_asked = strings(&page["asked"]);
        theirs_asked.sort();
        let theirs = [strings(&page["log"]).join(" ; "), page["tree"].as_str().unwrap().to_string(), theirs_asked.join(" ")];
        let mut ours = [ours.log(), ours.tree(), ours.asked().join(" ")];
        if let Some((_, most)) = GIVEN_UP.iter().find(|(page, _)| *page == name) {
            let free = ours[2].split_whitespace().all(|file| {
                let times = |asked: &str| asked.split_whitespace().filter(|other| *other == file).count();
                times(&theirs[2]) == 1 && times(&ours[2]) <= *most
            });
            if free {
                ours[2].clone_from(&theirs[2]);
            }
        }
        // The tags and texts, in any order.
        let pieces = |tree: &str| {
            let mut pieces: Vec<_> = tree.split('<').map(str::to_string).collect();
            pieces.sort();
            pieces
        };
        let reordered = pieces(&ours[1]) == pieces(&theirs[1]);
        let differs: Vec<_> = ["log", "tree", "asked"].into_iter().zip(ours.iter().zip(&theirs)).filter(|(_, (o, t))| o != t).collect();
        let gap = GAPS.iter().any(|(gap, _)| *gap == name);
        let part: Vec<_> = PARTS.iter().filter(|(page, ..)| *page == name).map(|(_, part, _)| *part).collect();
        if differs.is_empty() && (gap || !part.is_empty()) {
            wrong.push(format!("{name}: matches now, take it from the lists above"));
        }
        if !gap && differs.iter().any(|(what, _)| !part.contains(what) || *what == "tree" && !reordered) {
            let differs: Vec<_> = differs.iter().map(|(what, (o, t))| format!("  {what}\n    ours   {o}\n    Chrome {t}")).collect();
            wrong.push(format!("{name}\n{}", differs.join("\n")));
        }
    }
    assert!(wrong.is_empty(), "{} pages differ\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn recorded_pages_are_as_in_chrome_0() {
    recorded_pages(0, 4);
}

#[test]
fn recorded_pages_are_as_in_chrome_1() {
    recorded_pages(1, 4);
}

#[test]
fn recorded_pages_are_as_in_chrome_2() {
    recorded_pages(2, 4);
}

#[test]
fn recorded_pages_are_as_in_chrome_3() {
    recorded_pages(3, 4);
}

/// Two scripts that one script writes are asked for together, not one after the other.
#[test]
fn written_scripts_are_fetched_side_by_side() {
    let two = r"document.write('<script src=/a.js?400><\/script><script src=/b.js?400><\/script>')";
    let mut page = load(
        "<script>var t = Date.now()</script><script src=/two.js></script><script>log(Date.now() - t)</script>",
        &[("two.js", two), ("a.js", "log('a')"), ("b.js", "log('b')")],
    );
    let log = page.log();
    let took: u64 = log.strip_prefix("a ; b ; ").and_then(|ms| ms.parse().ok()).unwrap_or_else(|| panic!("{log}"));
    assert!((400..790).contains(&took), "the two took {took} ms");
}

/// The rest of the page is read again inside the element that was written: its nodes stay, and what they asked for.
#[test]
fn nothing_is_asked_for_twice_when_the_rest_of_the_page_moves() {
    let mut page = load(
        "<body><img id=before src=/0.png><script>var was = [before]</script><script src=/w.js></script><img id=i src=/i.png>\
         <link rel=stylesheet href=/s.css><script src=/a.js></script>",
        &[("w.js", "was.push(i); i.title = 't'; document.write('<div id=w>')"), ("a.js", "log(i.parentNode.id + (i === was[1]) + i.title)")],
    );
    assert_eq!(page.log(), "wtruet");
    assert_eq!(page.asked(), ["/0.png", "/a.js", "/i.png", "/s.css", "/w.js"]);
}

/// A written `<meta name=referrer>` and a written `<base>` hold for the scripts written behind them.
#[test]
fn a_written_referrer_policy_holds_for_written_scripts() {
    let mut page = load(
        r"<script>document.write('<meta name=referrer content=no-referrer><base href=/deep/><script src=a.js><\/script>')</script>",
        &[("a.js", "log('a')")],
    );
    assert_eq!(page.log(), "a");
    assert_eq!(*page.asked.lock().unwrap(), [("/deep/a.js".to_string(), None)]);
}

/// A script of the page that is gone when the parser comes to it still runs in its place.
#[test]
fn a_script_of_the_page_that_was_freed_runs_in_its_turn() {
    let mut page = load(
        "<body><script>var hold = document.getElementById('h'); if (hold) hold.innerHTML = ''; hold = null; log(1)</script>\
         <script>document.write('<b>'); log(2)</script><div id=h><script>log(3)</script></div><script>log(4)</script>",
        &[],
    );
    assert_eq!(page.log(), "1 ; 2 ; 3 ; 4");
}

/// One that the parser came to in a template runs when a script puts it into the document, and then never again.
#[test]
fn a_held_script_runs_once() {
    let mut page = load(
        "<body><script>document.write('<template id=t>')</script><script>log('held')</script></template>\
         <script>var s = document.getElementById('t').content.querySelector('script'); for (var i = 0; i < 2; i++) { document.body.append(s); s.remove() }\
         document.body.append(s); log('end')</script>",
        &[],
    );
    assert_eq!(page.log(), "held ; end");
}

/// The text is kept for as long as a parser script can write, and not longer.
#[test]
fn the_pages_text_is_let_go_after_its_last_parser_script() {
    for page in ["<body><p>a</p>", "<script>document.write('<b>')</script>x", "<script>stop()</script>x", "<script src=/none.js></script>"] {
        let page = load(page, &[]);
        let bindings = page.engine.views[&page.view].doc.bindings.as_ref().expect("bindings");
        assert_eq!(bindings.page_text_kept(), 0);
    }
}

/// What is over the limit is not written, nor what comes after it, and the console says so once.
#[test]
fn a_document_writes_no_more_than_the_limit() {
    let mut config = EngineConfig::default();
    config.inspector.buffer = true;
    let mut page = load_with(
        r"<body><script>document.write('<i id=a></i>'); document.write('<b id=b>' + 'x'.repeat(24 << 20)); document.write('<i id=c></i>');
          log(['a', 'b', 'c'].map((id) => !!document.getElementById(id)))</script><p id=d>",
        Vec::new(),
        4,
        config,
    );
    assert_eq!(page.log(), "true,false,false");
    assert_eq!(page.json("!!document.getElementById('d')"), Value::from(true));
    let errors = super::script_sizes_tests::console_errors(&page.engine, page.view, 0);
    assert_eq!(errors, ["Not written: a document may write 24 MiB and 5000 scripts, and this one has"]);
    assert_eq!(crate::script_sizes::ScriptSizeLimits::default().script, rustkit_bindings::MAX_WRITTEN_BYTES);
}

/// A script that was written and throws, or is stopped at the budget, leaves the rest of the page.
#[test]
fn the_page_goes_on_after_a_written_script_that_is_stopped() {
    let mut page = load(
        r"<body><script>document.write('<p id=a>a</p><script>for (;;) {}<\/script><p id=b>b</p>')</script><p id=c>c</p><script>log('later')</script>",
        &[],
    );
    assert_eq!(page.json("!!document.getElementById('a') + ' ' + !!document.getElementById('c')"), Value::from("true true"));
    let stopped = page.engine.script_log(page.view).unwrap_or_default().iter().any(|r| r.outcome != ScriptOutcome::Ran);
    assert!(stopped, "the script that runs for ever is on record");
}

/// The page's text is let go at the end of the parse, and a write after that is on record for what it is.
#[test]
fn a_write_after_the_load_is_reported_and_changes_nothing() {
    let mut page = load("<body><p id=p>p</p><script>setTimeout(() => { document.write('<b id=w>w</b>'); log('wrote') }, 10)</script>", &[]);
    assert_eq!(page.log(), "wrote");
    assert_eq!(page.json("!!document.getElementById('p') + ' ' + !!document.getElementById('w')"), Value::from("true false"));
}
