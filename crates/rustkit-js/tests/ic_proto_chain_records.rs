//! IC-PROTO-CHAIN thrash (the first full-suite A/B, Windows: Speedometer 0.735 -> 0.693, chartjs
//! +34%, WebComponents +25%): a deep read site that sees many receiver shapes (DOM wrappers of
//! many element kinds, objects built in many orders) must not record a new deep entry on every
//! miss. Each record walks the chain and makes a guard and weak references (GC-heap allocations),
//! so a site that keeps replacing its one entry pays more than the uncached walk it replaces.
//! Here one site reads a property 4 prototypes up from 64 receivers of 64 shapes, 20 rounds: the
//! site may record a few times while it fills, never per read.
//!
//! The VM counters are read once per process, so this is the only test in its binary and sets the
//! flag first. Runs in `cargo test -p rustkit-js` (CI and the batch).

use rustkit_js::{JsRuntime, vm_stats_ic_deep_records};

#[test]
fn a_deep_read_site_seeing_many_receiver_shapes_records_a_bounded_number_of_times() {
    assert_eq!(std::env::var_os("RUSTKIT_VM_STATS"), None, "run this test without the flag in the environment");
    // SAFETY: the only test in this binary; nothing else reads the environment concurrently.
    unsafe { std::env::set_var("RUSTKIT_VM_STATS", "1") };
    let mut rt = JsRuntime::new().unwrap();
    let before = vm_stats_ic_deep_records();
    let got = rt
        .evaluate_script(
            "var L1 = Object.create(Object.create(Object.create({ deepT: 1 })));\
             var rs = []; for (var i = 0; i < 64; i++) { var o = Object.create(L1); o['own' + i] = i; rs.push(o); }\
             function f(o) { return o.deepT }\
             var s = 0; for (var k = 0; k < 20; k++) for (var i = 0; i < 64; i++) s += f(rs[i]); String(s)",
        )
        .unwrap();
    let records = vm_stats_ic_deep_records() - before;
    assert_eq!(format!("{got:?}"), "String(\"1280\")");
    assert!(records <= 16, "one site recorded a deep read {records} times for 1280 reads of 64 receiver shapes");
}
