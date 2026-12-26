//! gc-buffer-bytes: buffers have a limit of their own. A collection's cost follows the live objects
//! it walks (tens of milliseconds on a real page's heap), so the more there are, the more dropped
//! buffer bytes may wait for one; and buffers the page keeps do not let more object garbage wait.
//! The counts are per thread, so these tests do not disturb each other.

use rustkit_js::JsRuntime;

const MIB: usize = 1 << 20;

fn runtime() -> JsRuntime {
    assert_eq!(std::env::var_os("HIWAVE_GC_POLICY"), None, "run this test without the policy in the environment");
    JsRuntime::new().unwrap()
}

/// `getImageData` once a frame on a page with a heap: 40 frames of 8 MiB, 320 MiB in all.
#[test]
fn a_page_with_many_live_objects_collects_less_often_for_dropped_buffers() {
    let mut rt = runtime();
    rt.evaluate_script("var live = []; for (var i = 0; i < 200000; i++) live.push({ a: i });").unwrap();
    boa_gc::force_collect();
    let (boxes, _) = boa_gc::heap_threshold();
    assert!((16 * MIB..60 * MIB).contains(&boxes), "{boxes} bytes of live objects: the counts below are for about 30 MiB");
    let before = boa_gc::work_counts().collections;
    rt.evaluate_script("var n = 0; for (var i = 0; i < 40; i++) { var b = new Uint8Array(8 << 20); n += b.length; }").unwrap();
    let ran = boa_gc::work_counts().collections - before;
    eprintln!("{} MiB of live objects: {ran} collections for 320 MiB of dropped buffers", boxes / MIB);
    assert!((1..=4).contains(&ran), "{ran} collections for 320 MiB of dropped buffers");
}

#[test]
fn kept_buffers_do_not_raise_the_limit_for_object_garbage() {
    let mut rt = runtime();
    rt.evaluate_script("var kept = [], n = 0; for (var i = 0; i < 25; i++) kept.push(new ArrayBuffer(8 << 20));").unwrap();
    let before = boa_gc::work_counts().collections;
    rt.evaluate_script("for (var i = 0; i < 1500000; i++) { var o = { a: i }; n += o.a; }").unwrap();
    assert!(boa_gc::work_counts().collections > before, "the objects made no collection run");
    let (_, threshold) = boa_gc::heap_threshold();
    assert!(threshold < 80 * MIB, "{} MiB of objects may pile up beside 200 MiB of kept buffers", threshold / MIB);
}
