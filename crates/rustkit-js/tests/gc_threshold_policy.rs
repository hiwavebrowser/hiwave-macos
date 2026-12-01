//! GC-THRESHOLD (Atlas): after a collection, boa_gc's threshold is max(64 MiB, live x 1.5).
//!
//! Upstream's policy started at 1 MiB and only ever raised the threshold, to live / 0.7, when a
//! collection left more than 70% of it live. A page that mostly makes garbage therefore kept a
//! threshold near 1 MiB and collected again and again, and a heap that stopped leaking (develop's
//! node table fixed, #1561) collected more often than a leaking one. On Speedometer 3.1 (legion5,
//! 2 rounds interleaved), the new policy took develop from 0.431/0.437 to 0.459/0.452, collections
//! 82 -> 28, longest pause 342 -> 374 ms, pauses over 200 ms 13 -> 13, peak RSS +1%.
//!
//! Runs in `cargo test -p rustkit-js` (CI and the batch). One test in this binary: the GC state is
//! per thread, and the threshold read here is this thread's.

use rustkit_js::JsRuntime;

const FLOOR: usize = 64 << 20;

#[test]
fn after_collections_of_garbage_the_threshold_is_at_least_the_floor() {
    let mut rt = JsRuntime::new().expect("runtime");
    // Several MB of short-lived garbage: past upstream's 1 MiB start, so collections run.
    rt.evaluate_script("var n = 0; for (var i = 0; i < 200000; i++) { var o = { a: i, b: [i, i, i] }; n += o.b.length; } n")
        .expect("garbage");
    let (live, threshold) = boa_gc::heap_threshold();
    assert!(
        threshold >= FLOOR,
        "threshold {} KiB with {} KiB live: below the 64 MiB floor",
        threshold >> 10,
        live >> 10
    );
}
