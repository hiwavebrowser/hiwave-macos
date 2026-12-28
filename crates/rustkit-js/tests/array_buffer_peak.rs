//! gc-buffer-bytes: an ArrayBuffer's bytes are malloc outside the collector's boxes. The collector
//! counted only the box, so a page that made and dropped large buffers kept them all until its
//! small objects alone passed the threshold. Counted, dropped buffers are freed within about 64 MiB
//! (the floor of their limit; higher on a page with a large heap, see array_buffer_limit.rs), and
//! buffers the page keeps raise the limit with them.
//! The peak is the whole process's, so this is the only test in its binary.

use rustkit_js::JsRuntime;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};

static LIVE: AtomicIsize = AtomicIsize::new(0);
static PEAK: AtomicIsize = AtomicIsize::new(0);

struct Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let now = LIVE.fetch_add(l.size() as isize, Ordering::Relaxed) + l.size() as isize;
        PEAK.fetch_max(now, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size() as isize, Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static A: Counting = Counting;

const MIB: isize = 1 << 20;

#[test]
fn dropped_buffers_are_freed_and_kept_ones_do_not_collect_every_time() {
    assert_eq!(std::env::var_os("HIWAVE_GC_POLICY"), None, "run this test without the policy in the environment");
    let mut rt = JsRuntime::new().unwrap();
    rt.evaluate_script("var kept = [], n = 0;").unwrap();
    boa_gc::force_collect();

    // 24 buffers of 15 MiB, each dropped for the next: 360 MiB if none is freed.
    let base = LIVE.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let before = boa_gc::work_counts().collections;
    rt.evaluate_script("for (var i = 0; i < 24; i++) { var b = new Uint8Array(15 << 20); b[i] = 1; n += b.length; } b = null;")
        .unwrap();
    let grew = PEAK.load(Ordering::Relaxed) - base;
    let ran = boa_gc::work_counts().collections - before;
    eprintln!("dropped: peak growth {} MiB, {ran} collections", grew / MIB);
    // The buffer still held (15), 64 of garbage past it, the one that passes the limit and the one
    // being made: seven buffers, 105 MiB.
    assert!(grew < 120 * MIB, "24 dropped buffers of 15 MiB raised live memory by {} MiB at peak", grew / MIB);
    assert!(ran <= 12, "{ran} collections for 24 dropped buffers");

    // 200 buffers of 1 MiB, all kept: each collection leaves them, so the limit follows them.
    boa_gc::force_collect();
    let before = boa_gc::work_counts().collections;
    rt.evaluate_script("for (var i = 0; i < 200; i++) kept.push(new ArrayBuffer(1 << 20));").unwrap();
    assert!(boa_gc::buffer_bytes() as isize >= 200 * MIB, "the kept buffers are not counted");
    // With them alive, small objects do not collect each time either.
    rt.evaluate_script("for (var i = 0; i < 20000; i++) { var o = { a: i }; n += o.a; }").unwrap();
    let ran = boa_gc::work_counts().collections - before;
    eprintln!("kept: {ran} collections");
    assert!(ran <= 8, "{ran} collections for 200 kept buffers and 20000 small objects");
}
