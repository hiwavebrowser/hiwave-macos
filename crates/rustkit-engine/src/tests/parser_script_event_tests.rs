//! A classic script in the markup fires `load` once it has run, and `error` when it could not be fetched (HTML, "execute
//! the script element"). Only module scripts and scripts a page inserted did: `<script src=... onload=...>`, the usual way
//! to start a library, never called back, and a loader that watches its script tags waited for ever.
//!
//! Chrome for Testing 148.0.7778.216 on the same page: docs/diagnostics/2026-12-21/parser_script_load_event_cft148.json.

use super::*;
use std::io::{Read, Write};

#[test]
fn a_classic_script_in_the_markup_fires_load_or_error() {
    let page = include_str!("../../../../docs/diagnostics/2026-12-21/parser_script_load_event.html");
    let listener = crate::test_server::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]).to_string();
            let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
            let name = path.split('?').next().unwrap_or("").trim_start_matches('/').trim_end_matches(".js");
            let (status, kind, body) = match name {
                "" => ("200 OK", "text/html", page.to_string()),
                "missing" => ("404 Not Found", "text/plain", String::new()),
                "throws" => ("200 OK", "text/javascript", "ran('throws');throw new Error('thrown');".to_string()),
                "syntax" => ("200 OK", "text/javascript", "ran('syntax'); var = 1;".to_string()),
                name => ("200 OK", "text/javascript", format!("ran('{name}');")),
            };
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap())).expect("loads");
    for _ in 0..4 {
        rt.block_on(engine.pump_live(view, 25));
    }
    let chrome: serde_json::Value =
        serde_json::from_str(include_str!("../../../../docs/diagnostics/2026-12-21/parser_script_load_event_cft148.json")).unwrap();
    // The engine words a syntax error its own way, and a `src` that names nothing to fetch
    // hears `error` in its place, not in a later task.
    let shown = |line: &str| if line.starts_with("window Uncaught SyntaxError") { "window Uncaught SyntaxError".to_string() } else { line.to_string() };
    for list in ["log", "asyncLog"] {
        let read = engine.execute_script(view, &format!("{list}.join('\\n')")).unwrap();
        let read = read.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&read).replace("\\n", "\n");
        let (mut got, mut want): (Vec<String>, Vec<String>) =
            (read.lines().map(shown).collect(), chrome[list].as_array().unwrap().iter().map(|l| shown(l.as_str().unwrap())).collect());
        let nothing_to_fetch = |lines: &mut Vec<String>| {
            let before = lines.len();
            lines.retain(|l| !l.starts_with("error empty") && !l.starts_with("error unparseable"));
            before - lines.len()
        };
        assert_eq!(nothing_to_fetch(&mut got), nothing_to_fetch(&mut want), "{list}: {read}");
        assert_eq!(got, want, "{list}");
    }
}

/// A page over `/ok.js` (logs `ran`) and a `/missing.js` that is a 404, loaded and given a few turns.
fn loaded(page: &str) -> (Engine, EngineViewId) {
    let server = crate::script_net_tests::serve_routes(vec![
        ("/", "text/html", page.to_string()),
        ("/ok.js", "text/javascript", "log.push('ran');".to_string()),
    ]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap())).expect("loads");
    for _ in 0..4 {
        rt.block_on(engine.pump_live(view, 25));
    }
    (engine, view)
}

/// The page's own context: `execute_script` refuses a view whose script engine panicked.
fn read_log(engine: &Engine, view: EngineViewId) -> String {
    let bindings = engine.views[&view].doc.bindings.as_ref().expect("bindings");
    match bindings.evaluate("log.join(' | ')").expect("log") {
        rustkit_js::JsValue::String(s) => s,
        other => panic!("{other:?}"),
    }
}

/// #2157 R1 and R2. Chrome 148: the document turns interactive before the first deferred script, also when that one is
/// missing.
#[test]
fn a_missing_first_deferred_script_reports_its_error_after_interactive() {
    let (engine, view) = loaded(
        "<script>var log = []; document.addEventListener('readystatechange', function () { log.push('state ' + document.readyState); }); \
         document.addEventListener('DOMContentLoaded', function () { log.push('dcl'); });</script>\
         <script defer src=/missing.js onerror=\"log.push('error in ' + document.readyState)\"></script>\
         <script defer src=/ok.js onload=\"log.push('loaded in ' + document.readyState)\"></script><p>x",
    );
    assert_eq!(read_log(&engine, view), "state interactive | error in interactive | ran | loaded in interactive | dcl | state complete");
}

/// Chrome 148: a `src` of HTML spaces names nothing, and a no-break space is part of the address.
#[test]
fn a_src_of_spaces_is_empty_and_a_no_break_space_is_not() {
    let events = |name: &str| format!("onload=\"log.push('{name} load')\" onerror=\"log.push('{name} error')\"");
    let (engine, view) = loaded(&format!(
        "<meta charset=utf-8><script>var log = [];</script><script src=\" \t\n\" {}></script><script src=\" /ok.js \" {}></script>\
         <script type=module src=\" \" {}></script><script type=module src=\"\u{a0}/ok.js\" {}></script>",
        events("spaces"),
        events("spaced"),
        events("module"),
        events("no-break")
    ));
    assert_eq!(read_log(&engine, view), "spaces error | ran | spaced load | module error | no-break error");
}

/// Chrome 148: `stop()` in a script's `error` handler ends the parser there, as it does in a script.
#[test]
fn stop_in_an_error_handler_ends_the_parser() {
    let (engine, view) = loaded(
        "<script>var log = [];</script><script src=/missing.js onerror=\"log.push('error'); stop()\"></script>\
         <script src=/ok.js onload=\"log.push('loaded')\"></script><script>log.push('inline')</script><p id=after>x",
    );
    assert_eq!(read_log(&engine, view), "error");
}

/// A panic inside a `load` or `error` handler is caught and logged, and no script or handler, a `readystatechange`
/// one included, runs on the page after it.
#[test]
fn a_panic_in_a_scripts_event_is_caught_and_ends_the_pages_scripts() {
    for (first, before) in [("ok", "ran"), ("missing", "")] {
        timer_turn_tests_hook::PANIC_AT.with(|at| *at.borrow_mut() = Some("script_event"));
        let (engine, view) = loaded(&format!(
            "<script>var log = []; document.addEventListener('readystatechange', function () {{ log.push('state ' + document.readyState); }});</script>\
             <script src=/{first}.js onload=\"log.push('loaded')\" onerror=\"log.push('error')\"></script>\
             <script src=/missing.js onerror=\"log.push('second error')\"></script><script src=/ok.js></script>\
             <script defer src=/ok.js></script><script type=module src=/missing.js onerror=\"log.push('module error')\"></script>"
        ));
        assert_eq!(read_log(&engine, view), before, "{first}.js");
        let panics = engine.script_log(view).expect("log").iter();
        let panics = panics.filter(|r| matches!(r.outcome, ScriptOutcome::EngineFailed(EngineFailure::Panic))).count();
        assert_eq!(panics, 1, "{first}.js");
    }
}
