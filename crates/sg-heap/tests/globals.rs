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

/// An object with one slot, a kind and a shape word, and what it took to make it.
fn tagged<'s>(scope: &'s sg_heap::Scope<W>, kind: u16, meta: u64) -> sg_heap::Local<'s> {
    let object = scope.alloc(kind, 1).unwrap();
    scope.set_meta(object, meta);
    object
}

#[test]
fn a_weak_global_holds_its_object_until_a_collection_with_edges() {
    let heap = small();
    let (weak, strong) = {
        let scope = heap.scope();
        (scope.weak_global(tagged(&scope, 1, 0)), scope.global(tagged(&scope, 1, 0)))
    };
    for _ in 0..2 {
        heap.scavenge();
        heap.collect();
        assert_eq!(heap.used_bytes(), 48, "a collection the heap runs for itself keeps both");
    }
    heap.collect_with(|_, _| None);
    assert_eq!(heap.used_bytes(), 24);
    let scope = heap.scope();
    assert_eq!(scope.get(scope.local(&weak)), NONE, "the weak global is empty now");
    assert_eq!(scope.kind(scope.local(&strong)), 1);
    // An empty weak global can be given something else, and is weak for that too.
    scope.set_global(&weak, tagged(&scope, 2, 0));
    drop(scope);
    heap.collect();
    assert_eq!(heap.used_bytes(), 48);
    heap.collect_with(|_, _| None);
    assert_eq!(heap.used_bytes(), 24);
}

#[test]
fn an_edge_from_a_live_object_keeps_a_weak_global() {
    for promoted in [false, true] {
        let heap = small();
        let scope = heap.scope();
        // `first` is held by a handle. Its shape word names `second`, whose shape word names `third`.
        let first = tagged(&scope, 5, 1);
        let [second, third, other] = {
            let inner = scope.child();
            let globals = [2, 3, 9].map(|meta| inner.weak_global(tagged(&inner, 5, meta)));
            if promoted {
                heap.scavenge();
                heap.scavenge();
            }
            globals
        };
        let edge = |kind: u16, meta: u64| {
            assert_eq!(kind, 5);
            [(1, &second), (2, &third)].into_iter().find(|edge| edge.0 == meta).map(|edge| edge.1)
        };
        heap.collect_with(edge);
        // A young object that only a weak global held is unreachable now, and goes with the next scavenge.
        assert_eq!(heap.used_bytes(), if promoted { 72 } else { 96 });
        heap.scavenge();
        assert_eq!(heap.used_bytes(), 72, "promoted: {promoted}");
        // Looked at through a scope of its own: a handle left behind would keep the object.
        let empty = |global| {
            let inner = scope.child();
            inner.get(inner.local(global)) == NONE
        };
        assert_eq!([&second, &third, &other].map(empty), [false, false, true]);
        {
            let inner = scope.child();
            assert_eq!((inner.meta(inner.local(&third)), inner.meta(first)), (3, 1));
        }
        // Without the first object nothing names the second, and without the second nothing names the third.
        scope.set_meta(first, 0);
        heap.collect_with(edge);
        heap.scavenge();
        assert_eq!(heap.used_bytes(), 24);
        assert_eq!([&second, &third].map(empty), [true, true]);
    }
}

#[test]
fn a_slot_a_weak_global_gave_back_is_not_weak_for_the_next_one() {
    let heap = small();
    let slots = heap.root_slots();
    {
        let scope = heap.scope();
        drop(scope.weak_global(tagged(&scope, 1, 0)));
    }
    let strong = cell(&heap, 4);
    assert_eq!(heap.root_slots(), slots + 1, "the same slot");
    heap.collect_with(|_, _| None);
    assert_eq!(number(&heap, &strong), int(4));
}
