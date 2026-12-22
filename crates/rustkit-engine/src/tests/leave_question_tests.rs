//! `beforeunload` and the question before a page is left ([`Engine::may_leave`]), as Chrome for Testing
//! 148.0.7778.216 decides it (docs/diagnostics/2026-12-21/unload_cft148.json, the `ask` and `activation` rows).

use super::*;
use rustkit_bindings::DialogKind;
use std::cell::RefCell;

type Asked = Rc<RefCell<Vec<DialogKind>>>;

fn page(script: &str, activate: bool, answer: DialogAnswer) -> (Engine, EngineViewId, Asked) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let asked = Asked::default();
    let log = asked.clone();
    engine.set_dialog_handler(Some(Rc::new(move |_, request: &DialogRequest| {
        log.borrow_mut().push(request.kind);
        answer.clone()
    })));
    let html = format!("<!doctype html><body style=\"height:200px\"><script>var heard = 0; addEventListener('beforeunload', function () {{ heard++; }}); {script}</script>");
    engine.load_html(view, &html).expect("loads");
    if activate {
        engine.mouse_down_at_point(view, 20.0, 20.0);
        engine.click_at_point(view, 20.0, 20.0);
    }
    (engine, view, asked)
}

#[test]
fn a_page_is_asked_for_only_when_it_wants_it_and_the_user_has_used_it() {
    for (script, asks) in [
        ("", false),
        ("addEventListener('beforeunload', function (e) { e.preventDefault(); });", true),
        ("addEventListener('beforeunload', function (e) { e.returnValue = 'x'; });", true),
        ("addEventListener('beforeunload', function (e) { e.returnValue = ''; });", false),
        ("addEventListener('beforeunload', function () { return 'x'; });", false),
        ("onbeforeunload = function () { return 'x'; };", true),
        ("onbeforeunload = function () { return ''; };", true),
        ("onbeforeunload = function () {};", false),
    ] {
        let (mut engine, view, asked) = page(script, true, DialogAnswer::Dismiss);
        assert_eq!(engine.may_leave(view, false), !asks, "{script}");
        assert_eq!(asked.borrow().len(), usize::from(asks), "{script}");
        // Not used by the user: heard, never asked.
        let (mut engine, view, asked) = page(script, false, DialogAnswer::Dismiss);
        assert!(engine.may_leave(view, false), "{script}");
        assert!(asked.borrow().is_empty(), "{script}");
        assert_eq!(engine.execute_script(view, "String(heard)").unwrap(), "String(\"1\")", "{script}");
    }
}

#[test]
fn the_answer_decides_and_a_reload_is_worded_as_one() {
    let asks = "onbeforeunload = function () { return 'x'; };";
    let (mut engine, view, asked) = page(asks, true, DialogAnswer::Accept);
    assert!(engine.may_leave(view, true));
    assert!(engine.may_leave(view, false));
    assert_eq!(*asked.borrow(), [DialogKind::Reload, DialogKind::Leave]);
}

#[test]
fn a_handler_that_never_returns_asks_nothing_and_shows_no_dialog_of_its_own() {
    let (mut engine, view, asked) = page("addEventListener('beforeunload', function () { alert('no'); for (;;) {} });", true, DialogAnswer::Dismiss);
    let started = std::time::Instant::now();
    assert!(engine.may_leave(view, false));
    assert!(started.elapsed() < std::time::Duration::from_secs(4), "{:?}", started.elapsed());
    assert!(asked.borrow().is_empty());
}

#[test]
fn the_window_can_tell_a_page_that_hears_beforeunload() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    for (html, hears) in [
        ("<p>x</p>", false),
        ("<script>addEventListener('beforeunload', function () {});</script>", true),
        ("<p>x</p>", false),
        ("<script>onbeforeunload = function () {};</script>", true),
        ("<body onbeforeunload=\"return 'x'\"><p>x</p>", true),
        ("<script>addEventListener('unload', function () {});</script>", false),
    ] {
        engine.load_html(view, html).unwrap();
        assert_eq!(engine.view_control(view).unwrap().hears_leaving(), hears, "{html}");
    }
}
