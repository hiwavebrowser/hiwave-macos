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
    // Without poison: the holder's slot still reads as a pointer after it is freed. The neighbour keeps its page.
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, ..Config::default() });
    let scope = heap.scope();
    let neighbour = scope.alloc(1, 1).unwrap();
    {
        let inner = scope.child();
        let holder = inner.alloc(1, 1).unwrap();
        promote(&heap);
        let young = inner.alloc(1, 1).unwrap();
        inner.store(holder, 0, young);
    }
    heap.collect();
    heap.scavenge();
    assert_eq!(heap.used_bytes(), 24, "only the neighbour: a freed holder keeps nothing alive");
    assert_eq!(scope.peek(neighbour, 0), NONE);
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

/// Gives every cell of `head`'s list a new object in slot 2, or drops the one it has.
fn attach(scope: &Scope<W>, head: Local, new: bool) {
    let s = scope.child();
    let at = s.immediate(NONE);
    s.assign(at, head);
    while s.get(at) != NONE {
        let inner = s.child();
        let value = if new { inner.alloc(2, 2).unwrap() } else { inner.immediate(NONE) };
        inner.store(at, 2, value);
        inner.load_into(at, at, 0);
    }
}

#[test]
fn holes_between_live_objects_are_used_again() {
    const CELLS: u32 = if cfg!(miri) { 50 } else { 6_000 };
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, ..Config::default() });
    let scope = heap.scope();
    let head = scope.immediate(NONE);
    for i in 0..CELLS {
        let s = scope.child();
        let cell = s.alloc(1, 3).unwrap();
        s.store(cell, 0, head);
        s.store_immediate(cell, 1, int(i));
        let held = s.alloc(2, 2).unwrap();
        s.store(cell, 2, held);
        s.assign(head, cell);
    }
    promote(&heap);
    let mapped = heap.old_mapped_bytes();
    for _ in 0..5 {
        attach(&scope, head, false);
        heap.collect();
        assert_eq!(heap.used_bytes(), CELLS as usize * 40, "the cells are left, with 32-byte holes between them");
        attach(&scope, head, true);
        promote(&heap);
        assert_eq!(heap.old_mapped_bytes(), mapped);
    }
    assert_eq!(numbers(&scope, head).len(), CELLS as usize);
}

#[test]
#[cfg_attr(miri, ignore = "tens of thousands of objects")]
fn neighbours_that_died_make_one_hole() {
    let heap = small();
    let scope = heap.scope();
    let kept = scope.alloc(1, 1).unwrap();
    {
        let inner = scope.child();
        let head = inner.immediate(NONE);
        list(&inner, head, 8_000);
        promote(&heap);
    }
    let mapped = heap.old_mapped_bytes();
    assert_eq!(mapped, 256 << 10, "one page, nearly full");
    heap.collect();
    let inner = scope.child();
    let all: Vec<_> = (0..4).map(|_| inner.alloc(1, 8_000).unwrap()).collect();
    promote(&heap);
    assert_eq!(heap.old_mapped_bytes(), mapped, "four objects of 64,016 bytes fit where the cells were");
    assert!(all.iter().all(|&object| inner.slots(object) == 8_000));
    assert_eq!(scope.slots(kept), 1);
}

#[test]
#[cfg_attr(miri, ignore = "tens of thousands of objects")]
fn memory_with_nothing_left_in_it_is_returned() {
    let heap = small();
    let scope = heap.scope();
    {
        let inner = scope.child();
        let head = inner.immediate(NONE);
        list(&inner, head, 20_000);
        inner.alloc(1, 10_000).unwrap();
        promote(&heap);
        assert!(heap.old_mapped_bytes() > 700_000);
    }
    heap.collect();
    assert_eq!((heap.old_mapped_bytes(), heap.used_bytes()), (0, 0));
}

#[test]
#[cfg_attr(miri, ignore = "tens of thousands of objects")]
fn a_growing_live_heap_is_collected_at_doublings() {
    let config = Config { nursery_bytes: 4096, first_old_collection_bytes: 40_000, ..Config::default() };
    let heap: Heap<W> = Heap::new(config);
    let scope = heap.scope();
    let head = scope.immediate(NONE);
    list(&scope, head, 20_000);
    let old = heap.counters().collections_old;
    assert!((3..=6).contains(&old), "{old} collections while 640 KB of live cells piled up from 40 KB");
}

#[test]
#[cfg_attr(miri, ignore = "tens of thousands of objects")]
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
#[cfg_attr(miri, ignore = "tens of thousands of objects")]
fn memory_held_by_holes_counts_against_the_limit() {
    const LIMIT: usize = 1 << 20;
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, max_old_bytes: LIMIT, ..Config::default() });
    let scope = heap.scope();
    // Three pages of 40-byte cells, each followed by 800 bytes that are dropped again.
    let head = scope.immediate(NONE);
    for i in 0..900 {
        let s = scope.child();
        let cell = s.alloc(1, 3).unwrap();
        s.store(cell, 0, head);
        s.store_immediate(cell, 1, int(i));
        let filler = s.alloc(2, 98).unwrap();
        s.store(cell, 2, filler);
        s.assign(head, cell);
    }
    promote(&heap);
    attach(&scope, head, false);
    heap.collect();
    assert!(heap.used_bytes() < 40_000 && heap.old_mapped_bytes() > 700_000);
    // Objects of 2,416 bytes fit almost none of the holes, so they need new pages.
    let kept = scope.immediate(NONE);
    for made in 0.. {
        let s = scope.child();
        let Ok(object) = s.alloc(1, 300) else { break };
        s.store(object, 0, kept);
        s.assign(kept, object);
        assert!(made < 10_000, "nothing stopped it");
    }
    let mapped = heap.old_mapped_bytes();
    assert!(mapped <= LIMIT + (256 << 10), "{mapped} bytes mapped under a limit of {LIMIT}");
    assert_eq!(numbers(&scope, head).len(), 900);
}

#[test]
#[cfg_attr(miri, ignore = "tens of thousands of objects")]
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

#[test]
fn remembered_starts_expire_even_when_a_neighbour_keeps_the_page_live() {
    for slots in [2, 9000] {
        let heap = small();
        let scope = heap.scope();
        let kept = scope.alloc(1, 2).unwrap();
        let dead = {
            let inner = scope.child();
            let other = inner.alloc(1, slots).unwrap();
            promote(&heap);
            inner.get(other)
        };
        for _ in 0..3 {
            assert_eq!(heap.kind_of(dead), Some(1));
        }
        heap.collect();
        assert_eq!(heap.kind_of(dead), None);
        assert_eq!(heap.kind_of(scope.get(kept)), Some(1));
    }
}
