//! The bridge into host functions is timed by stage, apart from the functions themselves, while host call timing
//! is on; with it off nothing is kept. Run by `cargo test -p rustkit-js` (the crate's suite in CI and the batch).

use std::time::{Duration, Instant};

use rustkit_js::{host_bridge_totals, host_call_rows, set_host_call_timing, JsRuntime, JsValue};

const CALLS: u64 = 200;
const NAP: Duration = Duration::from_millis(2);

fn runtime() -> JsRuntime {
    let mut rt = JsRuntime::new().unwrap();
    rt.register_host_function("quick", 2, Box::new(|args| JsValue::Number(args.len() as f64))).unwrap();
    rt.register_host_function(
        "slow",
        1,
        Box::new(|_| {
            std::thread::sleep(NAP);
            JsValue::String("done".into())
        }),
    )
    .unwrap();
    rt
}

#[test]
fn nothing_is_kept_while_timing_is_off() {
    let mut rt = runtime();
    let before = host_bridge_totals();
    rt.evaluate_script("for (var i = 0; i < 50; i++) quick('a', i)").unwrap();
    assert_eq!(host_bridge_totals(), before);
}

#[test]
fn each_call_is_counted_and_its_stages_are_apart_from_the_function() {
    let mut rt = runtime();
    set_host_call_timing(true);
    let before = host_bridge_totals();
    let began = Instant::now();
    rt.evaluate_script(&format!("for (var i = 0; i < {CALLS}; i++) quick('a text argument', i)")).unwrap();
    let wall = began.elapsed().as_secs_f64() * 1000.0;
    let quick = host_bridge_totals().since(&before);
    assert_eq!(quick.calls, CALLS);
    assert!(quick.lookup_ms > 0.0 && quick.args_ms > 0.0 && quick.result_ms > 0.0, "{quick:?}");
    assert_eq!(quick.unsplit_ms, 0.0, "a plain host function's stages are all marked");
    assert!(quick.ms() < wall, "the stages are inside the loop's time: {quick:?} of {wall} ms");

    // A function that sleeps: its sleep is the function's own (its row), and none of it is the bridge's.
    let before = host_bridge_totals();
    rt.evaluate_script("for (var i = 0; i < 20; i++) slow(i)").unwrap();
    let slow = host_bridge_totals().since(&before);
    set_host_call_timing(false);
    let slept = NAP.as_secs_f64() * 1000.0 * 20.0;
    assert_eq!(slow.calls, 20);
    assert!(slow.ms() < slept / 4.0, "the bridge's stages hold none of the function's {slept} ms: {slow:?}");
    let row = host_call_rows().into_iter().find(|r| r.name == "slow").expect("the function's row");
    assert!(row.ms >= slept * 0.9, "the function's row holds its own time: {row:?}");
}
