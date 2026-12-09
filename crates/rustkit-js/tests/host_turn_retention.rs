//! IDLE-GROWTH: the engine's own per-turn scripts must not pile up. An idle blank tab runs host
//! turns (`evaluate_host_turn`) on every live pump turn. A symbolized heap of the idle app grew by
//! ~4 MB/s, nearly all of it host-turn scripts parsed by `Context::eval` and their bytecode, dead
//! but not yet collected. The GC counts only its boxes (~1 KB a turn), not the parse tree, source
//! and bytecode they own (~10x that), against a 64 MiB floor, so it collected only every ~67k
//! turns, after several hundred MB. No collection is forced here, as none is in the app. Garbage
//! the collector counts is bounded by its threshold; what idle turns leave live must be that.

use rustkit_js::JsRuntime;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};

static BYTES: AtomicIsize = AtomicIsize::new(0);

struct Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        BYTES.fetch_add(l.size() as isize, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        BYTES.fetch_sub(l.size() as isize, Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static A: Counting = Counting;

fn idle(rt: &mut JsRuntime, turns: usize) {
    for _ in 0..turns {
        rt.evaluate_host_turn("return typeof __rk === 'object' && __a.length;", &[])
            .unwrap();
    }
}

#[test]
fn idle_host_turns_leave_only_garbage_the_collector_counts() {
    let mut rt = JsRuntime::new().unwrap();
    idle(&mut rt, 500); // warm up: caches, shapes, interned strings.
    let (bytes, (gc, _)) = (BYTES.load(Ordering::Relaxed), boa_gc::heap_threshold());
    idle(&mut rt, 2000);
    let (bytes_after, (gc_after, _)) = (BYTES.load(Ordering::Relaxed), boa_gc::heap_threshold());
    let (grew, counted) = (bytes_after - bytes, gc_after as isize - gc as isize);
    assert!(counted >= 0, "a collection ran mid-test ({gc} -> {gc_after} GC bytes): lengthen the floor or shorten the run");
    // ~9 KB a turn the collector cannot see when each turn compiles its script: ~18 MB.
    assert!(
        grew - counted < 64 * 1024,
        "2000 idle host turns left {grew} live bytes, {counted} of them counted by the collector"
    );
}
