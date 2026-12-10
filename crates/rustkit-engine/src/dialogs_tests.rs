//! Pages' alerts, confirms and prompts through the engine
//! (DIALOGS-ALERT-CONFIRM-PROMPT), against the pinned Chrome's answers
//! (CfT 148.0.7778.216, `tools/parity_oracle/dialog_cases.{mjs,json}`):
//! a same-origin frame's dialog reaches the engine's handler for its page's
//! view; the page's script and its timers wait for the dialog; an "are you
//! sure" `onsubmit` stops or lets through the submission; with no handler
//! nothing is shown. A test handler answers from a list and records what it
//! was asked, so no dialog is ever shown. Run by `cargo test -p
//! rustkit-engine --features headless dialogs_tests`.

use super::*;
use crate::error_page_script_tests::{serve, Server};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::Duration;

/// The engine's test hook: answers from `answers` in order (then
/// dismisses) and records each request with its view.
struct Answers {
    answers: RefCell<VecDeque<DialogAnswer>>,
    seen: RefCell<Vec<(EngineViewId, DialogRequest)>>,
}

fn auto_answer(engine: &mut Engine, answers: Vec<DialogAnswer>) -> Rc<Answers> {
    let state = Rc::new(Answers { answers: RefCell::new(answers.into()), seen: RefCell::new(Vec::new()) });
    let s = state.clone();
    engine.set_dialog_handler(Some(Rc::new(move |view: EngineViewId, request: &DialogRequest| {
        s.seen.borrow_mut().push((view, request.clone()));
        s.answers.borrow_mut().pop_front().unwrap_or(DialogAnswer::Dismiss)
    })));
    state
}

fn site(path: &str, _cookie: &str) -> (u16, &'static str, Vec<(&'static str, &'static str)>, String) {
    let page = match path {
        "/frame" => "<!doctype html><body><iframe src=\"/f/same\"></iframe><script>window.__log=[];onmessage=function(e){__log.push(e.data)}</script></body>",
        "/f/same" => "<!doctype html><script>onload=function(){parent.postMessage('frame:'+confirm('from frame'),'*')}</script>",
        "/block" => "<!doctype html><body><script>window.__log=[];onload=function(){setTimeout(function(){__log.push('timer')},0);__log.push('before');__log.push(String(confirm('wait')));__log.push('after')}</script></body>",
        "/form" => "<!doctype html><body style=\"margin:0\"><form action=\"/done\" onsubmit=\"return confirm('delete?')\"><button id=b style=\"display:block;width:200px;height:50px\">delete</button></form></body>",
        "/done" => "<!doctype html><p>done</p>",
        _ => return (404, "text/plain", vec![], String::new()),
    };
    (200, "text/html", vec![], page.to_string())
}

fn engine_with_frames() -> (Engine, EngineViewId, tokio::runtime::Runtime) {
    let config = EngineConfig { nested_contexts: true, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    (engine, view, rt)
}

fn load(engine: &mut Engine, view: EngineViewId, rt: &tokio::runtime::Runtime, server: &Server, path: &str) {
    rt.block_on(engine.load_url(view, server.url(path))).expect("load");
}

/// Pump the page until `done` answers true about `__log`, or 5 s.
fn log_until(engine: &mut Engine, view: EngineViewId, rt: &tokio::runtime::Runtime, done: impl Fn(&str) -> bool) -> String {
    let start = std::time::Instant::now();
    loop {
        rt.block_on(engine.pump_live(view, 50));
        let log = engine.execute_script(view, "String((window.__log || []).join(','))").unwrap_or_default();
        // execute_script answers the value's debug form: String("...").
        let log = log.strip_prefix("String(\"").and_then(|l| l.strip_suffix("\")")).unwrap_or(&log).to_string();
        if done(&log) || start.elapsed() > Duration::from_secs(5) {
            return log;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Chrome's `a same-origin iframe's confirm`: the frame's dialog is asked
/// of the page's view, marked as a frame's, and its answer is the frame's.
#[test]
fn a_same_origin_frames_confirm_reaches_the_handler() {
    let server = serve(site);
    let (mut engine, view, rt) = engine_with_frames();
    let answers = auto_answer(&mut engine, vec![DialogAnswer::Accept]);
    load(&mut engine, view, &rt, &server, "/frame");
    let log = log_until(&mut engine, view, &rt, |l| !l.is_empty());
    assert_eq!(log, "frame:true");
    let seen = answers.seen.borrow();
    assert_eq!(seen.len(), 1, "{seen:?}");
    let (asked_view, request) = &seen[0];
    assert_eq!(*asked_view, view);
    assert_eq!((request.kind, request.message.as_str(), request.frame), (DialogKind::Confirm, "from frame", true));
    assert_eq!(request.origin, server.url("/").origin().ascii_serialization());
}

/// Chrome's `a dialog blocks script and timers`: a timer due during the
/// dialog runs after the script that opened it.
#[test]
fn a_dialog_blocks_script_and_timers() {
    let server = serve(site);
    let (mut engine, view, rt) = engine_with_frames();
    engine.set_dialog_handler(Some(Rc::new(|_: EngineViewId, _: &DialogRequest| {
        std::thread::sleep(Duration::from_millis(300));
        DialogAnswer::Accept
    })));
    load(&mut engine, view, &rt, &server, "/block");
    assert_eq!(log_until(&mut engine, view, &rt, |l| l.contains("timer")), "before,true,after,timer");
}

/// The "are you sure" form: `onsubmit="return confirm(...)"`. Cancel stops
/// the submission; OK lets it through.
#[test]
fn a_confirm_in_onsubmit_decides_the_submission() {
    for (answer, submits) in [(DialogAnswer::Dismiss, false), (DialogAnswer::Accept, true)] {
        let server = serve(site);
        let (mut engine, view, rt) = engine_with_frames();
        let answers = auto_answer(&mut engine, vec![answer.clone()]);
        load(&mut engine, view, &rt, &server, "/form");
        engine.mouse_down_at_point(view, 100.0, 25.0);
        let clicked = engine.click_at_point(view, 100.0, 25.0);
        let navigation = clicked.navigate.or_else(|| engine.take_script_navigation(view));
        assert_eq!(answers.seen.borrow().len(), 1, "{answer:?}: the confirm was not asked");
        assert_eq!(navigation.as_deref().is_some_and(|u| u.contains("/done")), submits, "{answer:?}: {navigation:?}");
    }
}

/// With no handler (a headless capture), nothing is shown and the page
/// reads a cancelled confirm.
#[test]
fn without_a_handler_the_confirm_is_cancelled() {
    let server = serve(site);
    let (mut engine, view, rt) = engine_with_frames();
    load(&mut engine, view, &rt, &server, "/block");
    assert_eq!(log_until(&mut engine, view, &rt, |l| l.contains("timer")), "before,false,after,timer");
}
