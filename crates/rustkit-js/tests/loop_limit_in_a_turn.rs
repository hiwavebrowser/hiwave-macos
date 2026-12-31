//! While a watchdog turn is open, its time ends a runaway loop and a loop limit of its own applies, or none: a page's
//! long loop that would end is not stopped for how often it went round. Chrome has no such limit.
//!
//! Runs in `cargo test -p rustkit-js`.

use rustkit_js::{JsRuntime, JsValue, ThreadStamp, Watchdog};
use std::sync::Arc;
use std::time::Duration;

/// Many times round, in a function that is called often enough first to be compiled where the machine has a compiler.
const LONG: &str = "function go(n) { var i = 0; while (i < n) i++; return i; } for (var k = 0; k < 200; k++) go(50); go(300000)";

fn limited() -> (JsRuntime, Arc<ThreadStamp>, Watchdog) {
    let watchdog = Watchdog::spawn();
    let mut rt = JsRuntime::new().unwrap();
    rt.set_view_control(Some(watchdog.view_control()));
    rt.set_loop_iteration_limits(10_000, u64::MAX);
    let stamp = watchdog.thread_stamp();
    (rt, stamp, watchdog)
}

#[test]
fn a_long_loop_ends_by_itself_in_a_turn_and_is_stopped_outside_one() {
    let (mut rt, stamp, _watchdog) = limited();
    let outside = rt.evaluate_script(LONG).expect_err("no turn is open");
    assert!(outside.to_string().contains("Loop iteration limit"), "{outside}");
    rt.begin_turn(&stamp, Duration::from_secs(60));
    let inside = rt.evaluate_script(LONG);
    // A turn inside a turn leaves the outer one open.
    rt.begin_turn(&stamp, Duration::from_secs(60));
    rt.end_turn(&stamp);
    let after_the_inner = rt.evaluate_script(LONG);
    rt.end_turn(&stamp);
    assert!(matches!(inside, Ok(JsValue::Number(n)) if n == 300_000.0), "{inside:?}");
    assert!(matches!(after_the_inner, Ok(JsValue::Number(n)) if n == 300_000.0), "{after_the_inner:?}");
    let after = rt.evaluate_script(LONG).expect_err("the turn has ended");
    assert!(after.to_string().contains("Loop iteration limit"), "{after}");
}

/// With no limit, an endless loop is still stopped by the turn's time: straight away, in code that has run often, in a
/// callback a built-in runs and in a getter.
#[test]
fn the_turns_time_stops_an_endless_loop_without_a_limit() {
    for script in [
        "while (true) {}",
        "function go(n) { var i = 0; while (i < n) i++; return i; } for (var k = 0; k < 200; k++) go(50); go(Infinity)",
        "[1].forEach(function () { for (;;) {} })",
        "({ get x() { for (;;) {} } }).x",
        "try { for (;;) {} } finally { for (;;) {} }",
    ] {
        let (mut rt, stamp, _watchdog) = limited();
        rt.begin_turn(&stamp, Duration::from_millis(120));
        let ended = rt.evaluate_script(script);
        let hit = rt.take_deadline_hit();
        rt.end_turn(&stamp);
        assert!(ended.is_err() && hit, "{script}: {ended:?}, stopped by time: {hit}");
    }
}
