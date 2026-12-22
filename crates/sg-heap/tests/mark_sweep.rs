//! The old space's mark-sweep: what it frees, what it keeps, and when it runs.
//! Run with `cargo test -p sg-heap`, and under Miri with `cargo +nightly miri test -p sg-heap`.

mod common;

use common::{int, NONE, W};
use sg_heap::{Config, Heap, Local, OutOfMemory, Scope};

/// A small nursery, with poison written over whatever is freed.
fn small() -> Heap<W> {
    Heap::new(Config { nursery_bytes: 4096, stress: u32::MAX, ..Config::default() })
}

/// Survives twice: whatever was in the nursery is old now.
fn promote(heap: &Heap<W>) {
    heap.scavenge();
    heap.scavenge();
}

/// Slot 0 is the link to the next cell, slot 1 the cell's number.
fn list(scope: &Scope<W>, head: Local, cells: u32) {
    for i in 0..cells {
        let s = scope.child();
        let cell = s.alloc(1, 2).unwrap();
        s.store(cell, 0, head);
        s.store_immediate(cell, 1, int(i));
        s.assign(head, cell);
    }
}

fn numbers(scope: &Scope<W>, head: Local) -> Vec<W> {
    let s = scope.child();
    let at = s.immediate(NONE);
    s.assign(at, head);
    let mut out = Vec::new();
    while s.get(at) != NONE {
        out.push(s.peek(at, 1));
        s.load_into(at, at, 0);
    }
    out
}

#[test]
fn dead_old_objects_are_freed_and_live_ones_stay_put() {
    let heap = small();
    let scope = heap.scope();
    let kept = scope.alloc(1, 2).unwrap();
    scope.store_immediate(kept, 1, int(7));
    {
        let inner = scope.child();
        inner.alloc(1, 2).unwrap();
        promote(&heap);
    }
    assert_eq!(heap.used_bytes(), 64);
    let at = scope.get(kept);
    heap.collect();
    assert_eq!(heap.used_bytes(), 32);
    assert_eq!((scope.get(kept), scope.kind(kept), scope.peek(kept, 1)), (at, 1, int(7)));
    let counters = heap.counters();
    assert_eq!((counters.collections_old, counters.bytes_traced, counters.bytes_swept), (1, 32, 32));
    heap.collect();
    assert_eq!(heap.counters().bytes_swept, 32, "the mark bit was cleared, and nothing else died");
    assert_eq!(scope.peek(kept, 1), int(7));
}

#[test]
fn an_old_cycle_with_no_root_is_freed() {
    let heap = small();
    let scope = heap.scope();
    {
        let inner = scope.child();
        let (a, b) = (inner.alloc(1, 1).unwrap(), inner.alloc(1, 1).unwrap());
        inner.store(a, 0, b);
        inner.store(b, 0, a);
        promote(&heap);
    }
    heap.collect();
    assert_eq!(heap.used_bytes(), 0);
}

#[test]
fn a_graph_across_every_space_is_kept_whole() {
    let heap = small();
    let scope = heap.scope();
    let head = scope.immediate(NONE);
    list(&scope, head, 300);
    // Old, reached only through a large object, which is reached only through a young one.
    let big = scope.alloc(2, 10_000).unwrap();
    scope.store(big, 9_999, head);
    promote(&heap);
    let young = scope.alloc(3, 1).unwrap();
    scope.store(young, 0, big);
    let none = scope.immediate(NONE);
    let want: Vec<W> = (0..300).rev().map(int).collect();
    scope.assign(head, none);
    scope.assign(big, none);
    for _ in 0..3 {
        heap.collect();
        let s = scope.child();
        let big = s.load(young, 0);
        assert_eq!(numbers(&s, s.load(big, 9_999)), want);
    }
}

#[test]
fn a_dead_holder_leaves_the_remembered_set() {
    let heap = small();
    let scope = heap.scope();
    let next = {
        let inner = scope.child();
        let holder = inner.alloc(1, 1).unwrap();
        promote(&heap);
        let young = inner.alloc(1, 1).unwrap();
        inner.store(holder, 0, young);
        heap.used_bytes()
    };
    assert_eq!(next, 48);
    heap.collect();
    // The holder's memory is free now. A scavenge that still scanned it would read poison as an object.
    heap.scavenge();
    assert_eq!(heap.used_bytes(), 0);
    let object = scope.alloc(1, 2).unwrap();
    promote(&heap);
    assert_eq!((scope.slots(object), scope.peek(object, 0)), (2, NONE));
}

#[test]
fn a_dead_large_object_is_unmapped() {
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, max_old_bytes: 1 << 20, ..Config::default() });
    let scope = heap.scope();
    let kept = scope.alloc(1, 10_000).unwrap();
    scope.store_immediate(kept, 0, int(9));
    // 80,016 bytes each: far past the limit unless the dead ones go.
    for _ in 0..100 {
        scope.child().alloc(1, 10_000).unwrap();
    }
    assert_eq!(scope.peek(kept, 0), int(9));
}

#[test]
fn holes_between_live_objects_are_used_again() {
    // Room for three pages. 6,000 cells of 32 bytes fill most of one.
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, max_old_bytes: 3 << 18, ..Config::default() });
    let scope = heap.scope();
    let (kept, dead) = (scope.immediate(NONE), scope.immediate(NONE));
    let none = scope.immediate(NONE);
    for _ in 0..6_000 {
        list(&scope, kept, 1);
        list(&scope, dead, 1);
    }
    promote(&heap);
    for _ in 0..10 {
        scope.assign(dead, none);
        heap.collect();
        // As many again, into the holes the dead cells left between the live ones.
        list(&scope, dead, 6_000);
        promote(&heap);
    }
    assert_eq!((numbers(&scope, kept).len(), numbers(&scope, dead).len()), (6_000, 6_000));
}

#[test]
fn small_objects_hit_the_limit_and_the_heap_recovers() {
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, max_old_bytes: 1 << 20, ..Config::default() });
    let scope = heap.scope();
    let window = scope.alloc(1, 1_000).unwrap();
    let mut fit = 0;
    'full: for i in 0..1_000 {
        let s = scope.child();
        let row = s.alloc(1, 1_000).unwrap_or_else(|_| panic!("row {i}"));
        s.store(window, i, row);
        for j in 0..1_000 {
            let inner = s.child();
            match inner.alloc(1, 2) {
                Ok(cell) => inner.store(row, j, cell),
                Err(OutOfMemory) => break 'full,
            }
            fit += 1;
        }
    }
    assert!((20_000..40_000).contains(&fit), "{fit} live cells of 32 bytes in about 1 MiB");
    assert_eq!(scope.alloc(1, 2).err(), Some(OutOfMemory), "it stays full while everything is live");
    for i in 0..1_000 {
        scope.store_immediate(window, i, NONE);
    }
    scope.alloc(1, 2).unwrap();
    assert!(heap.used_bytes() < 100_000);
}

#[test]
fn garbage_that_got_old_is_collected_without_being_asked() {
    let config = Config { nursery_bytes: 4096, first_old_collection_bytes: 100_000, ..Config::default() };
    let heap: Heap<W> = Heap::new(config);
    let scope = heap.scope();
    let window = scope.alloc(1, 500).unwrap();
    let mut most = 0;
    for i in 0..20_000 {
        let s = scope.child();
        let cell = s.alloc(1, 2).unwrap();
        s.store_immediate(cell, 1, int(i));
        s.store(window, i % 500, cell);
        most = most.max(heap.used_bytes());
    }
    let counters = heap.counters();
    assert!(counters.bytes_promoted > 500_000, "the window outlives the nursery: {counters:?}");
    assert!(counters.collections_old >= 4 && counters.collections_old < 20, "{counters:?}");
    assert!(most < 150_000, "{most}");
    for i in 0..500 {
        let s = scope.child();
        assert_eq!(s.peek(s.load(window, i), 1), int(19_500 + i));
    }
}

#[test]
fn stress_collects_the_old_space_too() {
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, stress: 1, ..Config::default() });
    let scope = heap.scope();
    let head = scope.immediate(NONE);
    list(&scope, head, 50);
    assert_eq!(numbers(&scope, head).len(), 50);
    assert_eq!(heap.counters().collections_old, 50);
}
