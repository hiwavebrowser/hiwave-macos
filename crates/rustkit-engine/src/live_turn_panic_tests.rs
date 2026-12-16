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
    assert_eq!(read(&mut engine, id, "__ran.join('')"), "", "no timer runs in a context a panic came out of");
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
