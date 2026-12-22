//! Handles that outlive every scope, and the header word the object model owns.
//! Run with `cargo test -p sg-heap`, and under Miri with `cargo +nightly miri test -p sg-heap`.

mod common;

use common::{int, NONE, W};
use sg_heap::{Config, Global, Heap};

fn small() -> Heap<W> {
    Heap::new(Config { nursery_bytes: 4096, stress: u32::MAX, ..Config::default() })
}

fn cell(heap: &Heap<W>, number: u32) -> Global<W> {
    let scope = heap.scope();
    let object = scope.alloc(1, 1).unwrap();
    scope.store_immediate(object, 0, int(number));
    scope.global(object)
}

fn number(heap: &Heap<W>, global: &Global<W>) -> W {
    let scope = heap.scope();
    scope.peek(scope.local(global), 0)
}

#[test]
fn a_global_keeps_its_object_through_every_kind_of_collection() {
    let heap = small();
    let global = cell(&heap, 5);
    assert_eq!(heap.used_bytes(), 24);
    // Copied, promoted, then marked.
    for _ in 0..2 {
        heap.scavenge();
        assert_eq!(number(&heap, &global), int(5));
    }
    heap.collect();
    assert_eq!((number(&heap, &global), heap.used_bytes()), (int(5), 24));
}

#[test]
fn a_dropped_global_lets_go_and_its_slot_is_used_again() {
    let heap = small();
    let kept = cell(&heap, 1);
    let slots = heap.root_slots();
    for i in 0..100 {
        let global = cell(&heap, i);
        assert_eq!(number(&heap, &global), int(i));
    }
    assert_eq!(heap.root_slots(), slots + 1, "one slot served all hundred");
    heap.collect();
    assert_eq!((heap.used_bytes(), number(&heap, &kept)), (24, int(1)));
}

#[test]
fn a_global_can_be_pointed_at_something_else() {
    let heap = small();
    let global = cell(&heap, 1);
    {
        let scope = heap.scope();
        let other = scope.alloc(1, 1).unwrap();
        scope.store_immediate(other, 0, int(2));
        scope.set_global(&global, other);
        let number = scope.immediate(int(3));
        let second = scope.global(number);
        assert_eq!(scope.get(scope.local(&second)), int(3));
    }
    heap.collect();
    assert_eq!((number(&heap, &global), heap.used_bytes()), (int(2), 24));
}

#[test]
fn a_global_of_another_heap_is_refused() {
    let (heap, other) = (small(), small());
    let global = cell(&other, 1);
    let scope = heap.scope();
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| _ = scope.local(&global)));
    assert!(refused.is_err());
    drop(scope);
    drop(other);
    drop(global);
}

#[test]
fn the_shape_word_stays_with_its_object() {
    let heap = small();
    let scope = heap.scope();
    let object = scope.alloc(1, 1).unwrap();
    assert_eq!(scope.meta(object), 0);
    scope.set_meta(object, 0xABCD_0000_0007);
    for _ in 0..2 {
        heap.scavenge();
        assert_eq!(scope.meta(object), 0xABCD_0000_0007);
    }
    heap.collect();
    scope.set_meta(object, 8);
    assert_eq!((scope.meta(object), scope.kind(object), scope.peek(object, 0)), (8, 1, NONE));
}

#[test]
fn every_object_in_every_space_can_be_visited() {
    let heap = small();
    let scope = heap.scope();
    let make = |meta: u64, slots: u32| {
        let object = scope.alloc(meta as u16, slots).unwrap();
        scope.set_meta(object, meta);
        object
    };
    let (old, large) = (make(1, 1), make(2, 10_000));
    {
        let inner = scope.child();
        let dead = inner.alloc(9, 1).unwrap();
        inner.set_meta(dead, 9);
        heap.scavenge();
        heap.scavenge();
    }
    let young = make(3, 1);
    let seen = || {
        let mut metas = Vec::new();
        heap.for_each_meta(|kind, meta| {
            assert_eq!(u64::from(kind), meta);
            metas.push(meta)
        });
        metas.sort();
        metas
    };
    assert_eq!(seen(), [1, 2, 3, 9], "a dead object counts until it is collected");
    heap.collect();
    assert_eq!(seen(), [1, 2, 3]);
    assert_eq!([old, large, young].map(|object| scope.meta(object)), [1, 2, 3]);
    // The walk has the heap: allocating from inside it is a bug, and is refused.
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        heap.for_each_meta(|_, _| _ = scope.alloc(1, 1));
    }));
    assert!(refused.is_err());
}
