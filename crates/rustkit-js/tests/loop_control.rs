//! Keep negative tests finite even on a backend that ignores the host's control.
use rustkit_js::{control::Watchdog, JsRuntime, JsValue};

#[test]
fn host_loop_limit_stops_the_frame_and_recovers() {
    let mut rt = JsRuntime::new().unwrap();
    rt.set_loop_iteration_limit(32);
    for source in [
        "try { var i=0; while(i<5000) i++; } catch(e) { 'caught' }",
        "for(var i=0;i<5000;i++) { if(i%2) continue; }",
        "var i=0; do { ++i } while(i<5000);",
        "for(var item of new Array(5000)) {}",
        "function run(){var j=0;while(j<20) j++;} for(var i=0;i<100;i++) run();",
        "function fail(){throw 1} for(var i=0;i<100;i++) { try { fail() } catch(e) {} }",
    ] {
        assert!(rt.evaluate_script(source).is_err(), "{source}");
        assert!(matches!(rt.evaluate_script("6*7").unwrap(), JsValue::Number(n) if n == 42.0));
    }
    // Counts belong to a frame. Each invocation gets its own budget.
    rt.evaluate_script("function step(){for(var k=0;k<15;k++){} } for(var i=0;i<15;i++) step();").unwrap();
    rt.set_loop_iteration_limit(u64::MAX);
    rt.evaluate_script("for(var i=0;i<5000;i++){}").unwrap();
}

#[test]
fn a_loop_limit_with_no_stop_standing_bounds_the_finally_blocks_too() {
    // The limit ends the loop; the `finally` block's own loop is given a bounded amount of work and then ends,
    // with no stop from any watchdog.
    let mut rt = JsRuntime::new().unwrap();
    rt.set_loop_iteration_limit(32);
    assert!(rt.evaluate_script("var n = 0; try { for (;;) {} } finally { for (;;) { n++; } }").is_err());
    assert!(matches!(rt.evaluate_script("6*7").unwrap(), JsValue::Number(n) if n == 42.0));
}

#[test]
fn detached_watchdog_no_longer_interrupts_loops() {
    let mut rt = JsRuntime::new().unwrap();
    let control = Watchdog::shared().view_control();
    rt.set_view_control(Some(control.clone()));
    control.stop_all();
    let finite = "for(var i=0;i<50000;i++){}";
    assert!(rt.evaluate_script(finite).is_err());
    rt.set_view_control(None);
    rt.evaluate_script(finite).unwrap();
}
