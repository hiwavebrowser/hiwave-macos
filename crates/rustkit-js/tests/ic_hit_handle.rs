//! JIT plan S0 item 3, HIWAVE PATCH (ic-hit-handle): a monomorphic `GetPropertyByName` hit on a
//! data property reads the receiver straight from its register. Before, every read cloned the
//! register first (an object reference-count increment and decrement) and only then looked at
//! the cache. The count is the vm-stats handle-clone counter, on for this process; keep this the
//! only test in this binary (the counters are per process). Runs in rustkit-js's integration
//! tests.

use rustkit_js::{JsRuntime, JsValue};

#[test]
fn a_monomorphic_data_hit_does_not_clone_the_receiver() {
    unsafe { std::env::set_var("RUSTKIT_VM_STATS", "1") };
    let mut rt = JsRuntime::new().unwrap();
    // Two read sites, each one shape: an own property (`o.x`) and a method one prototype level up
    // read as data (`o.m`, not called). Warm both first so the counted run is all hits.
    rt.evaluate_script(
        "function P() { this.x = 1 } P.prototype.m = 2;\
         var o = new P();\
         var run = function (n) { var s = 0; for (var i = 0; i < n; i++) { s = s + o.x + o.m } return s };\
         run(2);",
    )
    .unwrap();
    let before = rustkit_js::vm_stats_get_by_name_handle_clones();
    let got = rt.evaluate_script("String(run(1000))").unwrap();
    let clones = rustkit_js::vm_stats_get_by_name_handle_clones() - before;
    assert!(matches!(&got, JsValue::String(s) if s == "3000"), "{got:?}");
    // 2000 hits. The few left are the script's own reads outside the loop (`String`, `run`).
    assert!(clones <= 4, "2000 monomorphic data hits cloned the receiver {clones} times");
}
