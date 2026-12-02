//! IC-PROTO-CHAIN (Athena's VM-counter profile, 2026-12-01): a read of a property found two or more
//! prototypes up hits the inline cache. Upstream marks such a slot NOT_CACHEABLE (ordinary_get's
//! set_not_cacheable_if_already_prototype), so every DOM wrapper read of nodeType / parentNode /
//! getAttribute (3-4 levels up to Node.prototype / Element.prototype) walked the chain:
//! NewsSite-Next 713k, NewsSite-Nuxt 1.04M, jQuery 1.11M such reads per 3 iterations. Here 1000
//! reads, 4 levels up, of a data property and of an accessor, and a method 3 levels up on a
//! built-in-ended class chain: each site may miss a handful of times (the first fills), never per read.
//!
//! The VM counters are read once per process, so this is the only test in its binary and sets the
//! flag first. Runs in `cargo test -p rustkit-js` (CI and the batch).

use rustkit_js::{JsRuntime, vm_stats_report};

fn misses(report: &str, name: &str) -> u64 {
    report
        .lines()
        .filter(|l| l.contains("GetPropertyByName") && l.split_whitespace().any(|w| w == name))
        .filter_map(|l| l.split_whitespace().last().and_then(|n| n.parse::<u64>().ok()))
        .sum()
}

#[test]
fn reads_found_several_prototypes_up_hit_the_inline_cache() {
    assert_eq!(std::env::var_os("RUSTKIT_VM_STATS"), None, "run this test without the flag in the environment");
    // SAFETY: the only test in this binary; nothing else reads the environment concurrently.
    unsafe { std::env::set_var("RUSTKIT_VM_STATS", "1") };
    let mut rt = JsRuntime::new().unwrap();
    rt.evaluate_script(
        "var L4 = { deepData: 1 }; Object.defineProperty(L4, 'deepGet', { get: function () { return 2 } });\
         var L1 = Object.create(Object.create(Object.create(L4)));\
         class A { deepMethod() { return 3 } } class B extends A {} class C extends B {}\
         var s = 0; for (var j = 0; j < 1000; j++) { var o = Object.create(L1), c = new C(); s += o.deepData + o.deepGet + c.deepMethod(); } s",
    )
    .unwrap();
    let report = vm_stats_report();
    let (d, g, m) = (misses(&report, "deepData"), misses(&report, "deepGet"), misses(&report, "deepMethod"));
    assert!(
        d < 20 && g < 20 && m < 20,
        "deep reads missed the cache: deepData {d}, deepGet {g}, deepMethod {m} of 1000 each\n{report}"
    );
}
