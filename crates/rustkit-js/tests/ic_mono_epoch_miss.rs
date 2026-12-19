//! IC-MONO-V2 companion: when the monomorphic site's shape dies with its objects, the next
//! hits miss, refill the site, and still read the right values. `ic_mono_epoch.rs` keeps a
//! live shape (`keep`) so it can pin the hit-path weak check after a collection; this binary
//! is the dead-shape miss path. One test only: the GC epoch and vm-stats counters are
//! process-wide (same rule as `ic_mono_epoch.rs` / #1559 nit 3).

use rustkit_js::{JsRuntime, JsValue};

#[test]
fn a_monomorphic_site_refills_after_its_shape_dies() {
    unsafe { std::env::set_var("RUSTKIT_VM_STATS", "1") };
    let mut rt = JsRuntime::new().unwrap();
    // No `keep`: every object is temporary, so a collection can free the shape the site holds.
    rt.evaluate_script(
        "var f = function (o) { return o.x };\
         var run = function (g, n) { var s = 0; for (var i = 1; i < n; i++) s = s + g({ x: i }); return s };\
         f({ x: 0 });",
    )
    .unwrap();
    let before = rustkit_js::vm_stats_ic_mono_weak_checks();
    let got = rt.evaluate_script("String(run(f, 1000))").unwrap();
    let checks = rustkit_js::vm_stats_ic_mono_weak_checks() - before;
    assert!(matches!(&got, JsValue::String(s) if *s == (999 * 1000 / 2).to_string()), "{got:?}");
    assert!(checks <= 3, "999 hits before a collection checked the weak {checks} times");

    // Drop every live object of that shape, then collect. The site's weak goes dead; the next
    // run must miss, refill, and still sum 1..999. Hit-path weak checks stay low (miss refill
    // does not walk the "still-alive after epoch bump" path for those 999 hits).
    boa_gc::force_collect();
    let before = rustkit_js::vm_stats_ic_mono_weak_checks();
    let got = rt.evaluate_script("String(run(f, 1000))").unwrap();
    let checks = rustkit_js::vm_stats_ic_mono_weak_checks() - before;
    assert!(matches!(&got, JsValue::String(s) if *s == (999 * 1000 / 2).to_string()), "{got:?}");
    assert!(
        checks <= 3,
        "after the shape died, refill still checked the weak {checks} times on the hit path"
    );
}
