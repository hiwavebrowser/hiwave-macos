//! LIVE-TURN-PANIC-RETIRE: a panic out of a live turn's timers retires the document's script. The context
//! may be left mid-call (a call frame pushed, the realm and recursion depth unrestored), so the turns
//! after it must not run script in it. The load paths stop at their own `poisoned`; before this, the
//! live turn only logged the panic and ran the next turn's timers in the same context.

use super::*;

const PAGE: &str = "<html><body><div id=t>t</div></body></html>";

fn view() -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 400, 300)).expect("headless view");
    engine.load_html(id, PAGE).expect("load_html");
    (engine, id)
}

fn read(engine: &mut Engine, id: EngineViewId, script: &str) -> String {
    let out = engine.execute_script(id, &format!("String({script})")).expect("script");
    out.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&out).to_string()
}

fn turns(engine: &mut Engine, id: EngineViewId, n: u64) {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
    for k in 0..n {
        rt.block_on(engine.pump_live(id, 16 * (k + 1)));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// A timer slice that panics ends that view's script: the timers it held do not run on the next turns, and
/// the panic is in the script log as a load-time one is.
#[test]
fn a_panic_in_a_live_turns_timers_stops_the_timers_that_follow() {
    let (mut engine, id) = view();
    engine.execute_script(id, "window.__ran = []; setTimeout(function () { __ran.push('a'); }, 0); setTimeout(function () { __ran.push('b'); }, 0);").expect("timers");
    timer_turn_tests_hook::PANIC_NEXT.with(|n| n.set(true));
    turns(&mut engine, id, 6);
    timer_turn_tests_hook::PANIC_NEXT.with(|n| n.set(false));
    assert_eq!(peek(&engine, id, "__ran.join('')"), "String(\"\")", "no timer runs in a context a panic came out of");
    let log = engine.script_log(id).expect("view");
    assert!(
        log.iter().any(|r| matches!(r.outcome, ScriptOutcome::EngineFailed(EngineFailure::Panic))),
        "the panic is logged: {log:?}"
    );
}

/// Without a panic the same two timers run, so the test above is about the retire and not the setup.
#[test]
fn the_same_timers_run_when_nothing_panics() {
    let (mut engine, id) = view();
    engine.execute_script(id, "window.__ran = []; setTimeout(function () { __ran.push('a'); }, 0); setTimeout(function () { __ran.push('b'); }, 0);").expect("timers");
    turns(&mut engine, id, 6);
    assert_eq!(read(&mut engine, id, "__ran.join('')"), "ab");
}

/// What the page's own context says, read from the test (the engine's `execute_script` refuses a retired
/// view, which is the point of the tests below).
fn peek(engine: &Engine, id: EngineViewId, script: &str) -> String {
    let bindings = engine.views.get(&id).and_then(|v| v.doc.bindings.as_ref()).expect("bindings");
    match bindings.evaluate(script) {
        Ok(v) => format!("{v:?}"),
        Err(e) => format!("error: {e}"),
    }
}

const CLICK_PAGE: &str = "<html><body style='margin:0'><button id=b style='position:absolute;left:0;top:0;width:100px;height:40px' \
    onclick='window.__n = (window.__n || 0) + 1'>go</button></body></html>";

fn click_view() -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 400, 300)).expect("headless view");
    engine.load_html(id, CLICK_PAGE).expect("load_html");
    engine.render_view(id).expect("render");
    (engine, id)
}

fn retire(engine: &mut Engine, id: EngineViewId) {
    engine.execute_script(id, "setTimeout(function () {}, 0)").expect("timer");
    timer_turn_tests_hook::PANIC_NEXT.with(|n| n.set(true));
    turns(engine, id, 4);
    timer_turn_tests_hook::PANIC_NEXT.with(|n| n.set(false));
    assert!(engine.script_retired(id), "the panic retired the view");
}

/// `execute_script` on a retired view is refused and runs nothing.
#[test]
fn execute_script_on_a_retired_view_is_refused() {
    let (mut engine, id) = view();
    engine.execute_script(id, "window.__x = 'before'").expect("runs before");
    retire(&mut engine, id);
    let got = engine.execute_script(id, "window.__x = 'after'");
    assert!(got.is_err(), "refused: {got:?}");
    assert!(format!("{got:?}").contains("panicked"), "says why: {got:?}");
    assert!(peek(&engine, id, "window.__x").contains("before"), "nothing ran: {}", peek(&engine, id, "window.__x"));
}

/// A click on a retired view reaches no listener. The control: the same click before the panic runs it.
#[test]
fn a_click_on_a_retired_view_runs_no_listener() {
    let (mut engine, id) = click_view();
    engine.click_at_point(id, 10.0, 10.0);
    assert!(peek(&engine, id, "String(window.__n)").contains('1'), "the control click ran its listener: {}", peek(&engine, id, "String(window.__n)"));
    retire(&mut engine, id);
    engine.click_at_point(id, 10.0, 10.0);
    assert!(peek(&engine, id, "String(window.__n)").contains('1'), "a retired view's listener did not run again: {}", peek(&engine, id, "String(window.__n)"));
}

/// A panic in a script `load_html` runs (the load paths' `poisoned`) retires the view too: one flag.
#[test]
fn a_panic_in_a_html_load_script_retires_the_view() {
    let page = "<html><body><script>window.__ran = 1;</script></body></html>";
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 400, 300)).expect("headless view");
    timer_turn_tests_hook::PANIC_LOAD_SCRIPT.with(|n| n.set(true));
    engine.load_html(id, page).expect("load_html");
    timer_turn_tests_hook::PANIC_LOAD_SCRIPT.with(|n| n.set(false));
    assert!(engine.script_retired(id), "a load that panicked is retired");
    assert!(engine.execute_script(id, "1").is_err());

    let mut control = Engine::new(EngineConfig::default()).expect("engine");
    let cid = control.create_headless_view(Bounds::new(0, 0, 400, 300)).expect("headless view");
    control.load_html(cid, page).expect("load_html");
    assert!(!control.script_retired(cid), "a load that did not panic is not");
    assert_eq!(read(&mut control, cid, "window.__ran"), "1");
}

/// The same for a panic in the timer horizon of a `load_url` load (`run_page_scripts_with`).
#[test]
fn a_panic_in_a_loads_timer_horizon_retires_the_view() {
    use crate::script_net_tests::serve_routes;
    let server = serve_routes(vec![(
        "/",
        "text/html",
        "<html><body><script>setTimeout(function () { window.__ran = 1; }, 0);</script></body></html>".to_string(),
    )]);
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 400, 300)).expect("headless view");
    timer_turn_tests_hook::PANIC_NEXT.with(|n| n.set(true));
    rt.block_on(engine.load_url(id, url.clone())).expect("load_url");
    timer_turn_tests_hook::PANIC_NEXT.with(|n| n.set(false));
    assert!(engine.script_retired(id), "a load whose timers panicked is retired");

    let mut control = Engine::new(EngineConfig::default()).expect("engine");
    let cid = control.create_headless_view(Bounds::new(0, 0, 400, 300)).expect("headless view");
    rt.block_on(control.load_url(cid, url)).expect("load_url");
    assert!(!control.script_retired(cid));
    assert_eq!(read(&mut control, cid, "window.__ran"), "1");
}
