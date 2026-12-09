//! IDLE-GROWTH: the engine's own per-turn scripts must not pile up. An idle blank tab runs host
//! turns (`evaluate_host_turn`) on every live pump turn. A symbolized heap of the idle app grew by
//! ~4 MB/s, nearly all of it host-turn scripts parsed by `Context::eval` and their bytecode, dead
//! but not yet collected. The GC counts only its boxes (~1 KB a turn), not the parse tree, source
//! and bytecode they own (~10x that), against a 64 MiB floor, so it collected only every ~67k
//! turns, after several hundred MB. No collection is forced here, as none is in the app: an idle
//! engine's live allocation count must stay bounded however many turns it runs.

use rustkit_js::JsRuntime;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};

static LIVE: AtomicIsize = AtomicIsize::new(0);

struct Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LIVE.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(1, Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static A: Counting = Counting;

fn idle(rt: &mut JsRuntime, turns: usize) {
    for _ in 0..turns {
        rt.evaluate_host_turn("return __a[0] + 1;", &["x"]).unwrap();
    }
}

#[test]
fn idle_host_turns_keep_the_live_allocation_count_bounded() {
    let mut rt = JsRuntime::new().unwrap();
    idle(&mut rt, 500); // warm up: caches, shapes, interned strings.
    let before = LIVE.load(Ordering::Relaxed);
    idle(&mut rt, 2000);
    let after = LIVE.load(Ordering::Relaxed);
    let grew = after - before;
    // ~12 live allocations a turn while each turn's script waits for a collection: ~25k.
    assert!(grew < 500, "2000 idle host turns left {grew} more live allocations");
}

