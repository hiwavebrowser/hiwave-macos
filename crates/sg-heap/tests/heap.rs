//! The heap's rules, one per test: moving, promotion, the write barrier, handles and stress.
//! Run with `cargo test -p sg-heap`, and under Miri with `cargo +nightly miri test -p sg-heap`.

mod common;

use common::{int, NONE, W};
use sg_heap::{Config, Counters, Heap, OutOfMemory, Word, MAX_SLOTS};
use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// 512-byte semispaces: 16 objects of two slots. The stress count is never reached; it turns on poisoning, so a
/// pointer the collector failed to update reads as poison and not as the old contents.
fn small() -> Heap<W> {
    Heap::new(Config { nursery_bytes: 512, stress: u32::MAX, ..Config::default() })
}

fn panics(f: impl FnOnce()) -> bool {
    catch_unwind(AssertUnwindSafe(f)).is_err()
}

#[test]
fn a_new_object_has_its_kind_and_empty_slots() {
    let heap = small();
    let scope = heap.scope();
    let object = scope.alloc(7, 3).unwrap();
    assert_eq!((scope.kind(object), scope.slots(object)), (7, 3));
    assert_eq!([0, 1, 2].map(|i| scope.peek(object, i)), [NONE; 3]);
    let want = Counters { allocations: 1, allocated_bytes: 40, ..Counters::default() };
    assert_eq!(heap.counters(), want, "header, shape word and three slots");
}

#[test]
fn a_scavenge_moves_the_object_and_keeps_its_contents() {
    let heap = small();
    let scope = heap.scope();
    let object = scope.alloc(9, 2).unwrap();
    scope.store_immediate(object, 1, int(42));
    let before = scope.get(object);
    heap.scavenge();
    assert_ne!(scope.get(object), before);
    assert_eq!((scope.kind(object), scope.slots(object)), (9, 2));
    assert_eq!((scope.peek(object, 0), scope.peek(object, 1)), (NONE, int(42)));
    assert_eq!(heap.counters().bytes_copied, 32);
}

#[test]
fn unreachable_objects_are_dropped() {
    let heap = small();
    let scope = heap.scope();
    let kept = scope.alloc(0, 2).unwrap();
    {
        let inner = scope.child();
        inner.alloc(0, 2).unwrap();
        inner.alloc(0, 2).unwrap();
    }
    assert_eq!(heap.used_bytes(), 96);
    heap.scavenge();
    assert_eq!(heap.used_bytes(), 32);
    assert_eq!(scope.slots(kept), 2);
}

#[test]
fn a_cycle_and_a_shared_object_are_copied_once() {
    let heap = small();
    let scope = heap.scope();
    let (a, b) = (scope.alloc(1, 2).unwrap(), scope.alloc(2, 2).unwrap());
    scope.store(a, 0, b);
    scope.store(a, 1, b);
    scope.store(b, 0, a);
    scope.store(b, 1, b);
    heap.scavenge();
    assert_eq!((scope.peek(a, 0), scope.peek(a, 1)), (scope.get(b), scope.get(b)));
    assert_eq!((scope.peek(b, 0), scope.peek(b, 1)), (scope.get(a), scope.get(b)));
    assert_eq!(heap.counters().bytes_copied, 64);
}

#[test]
fn the_second_survival_promotes_and_the_third_moves_nothing() {
    let heap = small();
    let scope = heap.scope();
    let object = scope.alloc(3, 2).unwrap();
    heap.scavenge();
    heap.scavenge();
    let counters = heap.counters();
    assert_eq!((counters.bytes_copied, counters.bytes_promoted), (32, 32));
    let old = scope.get(object);
    heap.scavenge();
    assert_eq!(scope.get(object), old);
    let want = Counters { collections_young: 3, ..counters };
    assert_eq!(heap.counters(), want);
}

#[test]
fn an_old_object_keeps_a_young_one_alive() {
    let heap = small();
    let scope = heap.scope();
    let holder = scope.alloc(0, 1).unwrap();
    heap.scavenge();
    heap.scavenge();
    {
        let inner = scope.child();
        let young = inner.alloc(5, 1).unwrap();
        inner.store_immediate(young, 0, int(77));
        inner.store(holder, 0, young);
    }
    // Copied, promoted, then left alone: the holder must be remembered across the first one.
    for _ in 0..3 {
        heap.scavenge();
        let inner = scope.child();
        let young = inner.load(holder, 0);
        assert_eq!((inner.kind(young), inner.peek(young, 0)), (5, int(77)));
    }
    let counters = heap.counters();
    assert_eq!((counters.bytes_copied, counters.bytes_promoted), (48, 48));
}

#[test]
fn an_object_promoted_before_its_child_keeps_it_alive() {
    let heap = small();
    let scope = heap.scope();
    let holder = scope.alloc(0, 1).unwrap();
    heap.scavenge();
    {
        let inner = scope.child();
        let young = inner.alloc(5, 1).unwrap();
        inner.store_immediate(young, 0, int(78));
        inner.store(holder, 0, young);
    }
    // The holder is promoted here while the child is only copied; no store runs the barrier.
    for _ in 0..3 {
        heap.scavenge();
        let inner = scope.child();
        let young = inner.load(holder, 0);
        assert_eq!(inner.peek(young, 0), int(78));
    }
}

#[test]
fn a_dropped_old_reference_stops_keeping_the_young_object() {
    let heap = small();
    let scope = heap.scope();
    let holder = scope.alloc(0, 1).unwrap();
    heap.scavenge();
    heap.scavenge();
    let used = heap.used_bytes();
    {
        let inner = scope.child();
        let young = inner.alloc(0, 1).unwrap();
        inner.store(holder, 0, young);
        inner.store_immediate(holder, 0, int(1));
    }
    heap.scavenge();
    assert_eq!(heap.used_bytes(), used);
}

#[test]
fn a_large_object_is_old_from_birth_and_never_moves() {
    let heap = small();
    let scope = heap.scope();
    for slots in [100, 10_000] {
        let big = scope.alloc(4, slots).unwrap();
        let at = scope.get(big);
        let young = scope.alloc(0, 1).unwrap();
        scope.store_immediate(young, 0, int(slots));
        scope.store(big, slots - 1, young);
        heap.scavenge();
        assert_eq!(scope.get(big), at);
        assert_eq!(scope.peek(big, slots - 1), scope.get(young));
        assert_eq!(scope.peek(young, 0), int(slots));
    }
}

#[test]
fn a_nursery_full_of_survivors_overflows_into_the_old_space() {
    let heap = small();
    let scope = heap.scope();
    let all: Vec<_> = (0..100)
        .map(|i| {
            let object = scope.alloc(0, 2).unwrap();
            scope.store_immediate(object, 0, int(i));
            object
        })
        .collect();
    for (i, &object) in all.iter().enumerate() {
        assert_eq!(scope.peek(object, 0), int(i as u32));
    }
}

#[test]
fn a_value_escapes_its_scope() {
    let heap = small();
    let scope = heap.scope();
    let kept = {
        let child = scope.escapable();
        child.escape(|inner| {
            inner.alloc(0, 1).unwrap();
            let object = inner.alloc(6, 1).unwrap();
            inner.store_immediate(object, 0, int(5));
            object
        })
    };
    heap.scavenge();
    assert_eq!((scope.kind(kept), scope.peek(kept, 0)), (6, int(5)));
    assert_eq!(heap.used_bytes(), 24, "only the escaped object is rooted");
}

#[test]
fn misuse_panics() {
    let heap = small();
    let scope = heap.scope();
    let object = scope.alloc(0, 2).unwrap();
    let number = scope.immediate(int(1));
    let raw = scope.get(object);
    assert!(panics(|| drop(heap.scope())), "two outermost scopes");
    assert!(panics(|| scope.store(object, 2, number)), "a slot past the end");
    assert!(panics(|| _ = scope.peek(number, 0)), "a slot of a number");
    assert!(panics(|| _ = scope.immediate(raw)), "rooting a raw pointer");
    assert!(panics(|| scope.store_immediate(object, 0, raw)), "storing a raw pointer");
    let child = scope.child();
    assert!(panics(|| _ = scope.alloc(0, 1)), "a handle in a scope that is not innermost");
    drop(child);
    scope.alloc(0, 1).unwrap();
}

#[test]
fn stress_collects_before_every_nth_allocation() {
    for (stress, want) in [(1, 12), (5, 2), (0, 0)] {
        let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, stress, ..Config::default() });
        let scope = heap.scope();
        for _ in 0..12 {
            scope.alloc(0, 1).unwrap();
        }
        assert_eq!(heap.counters().collections_young, want, "stress {stress}");
    }
}

#[test]
fn an_object_with_too_many_slots_is_refused() {
    let heap = small();
    let scope = heap.scope();
    for slots in [MAX_SLOTS + 1, u32::MAX] {
        assert_eq!(scope.alloc(0, slots).err(), Some(OutOfMemory));
    }
    assert_eq!(heap.counters(), Counters::default(), "a refused allocation changes nothing");
    scope.alloc(0, 1).unwrap();
}

#[test]
fn allocation_fails_at_the_limit_and_the_heap_still_works() {
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 512, max_old_bytes: 1 << 20, ..Config::default() });
    let scope = heap.scope();
    let first = scope.alloc(0, 10_000).unwrap();
    scope.store_immediate(first, 9_999, int(3));
    let more = (0..100).take_while(|_| scope.alloc(0, 10_000).is_ok()).count();
    assert_eq!(more, 12, "13 objects of 80,016 bytes fit in 1 MiB");
    let small = scope.alloc(0, 1).unwrap();
    scope.store(small, 0, first);
    heap.scavenge();
    assert_eq!(scope.peek(scope.load(small, 0), 9_999), int(3));
}

thread_local!(static BREAK: Cell<bool> = const { Cell::new(false) });

/// `W`, except that it breaks `Word`'s contract on demand: the only way to panic inside a scavenge on purpose.
#[derive(Clone, Copy)]
struct Panicky(W);

// SAFETY: as `W` until `BREAK` is set. After that the process must abort, which is what the test checks.
unsafe impl Word for Panicky {
    const EMPTY: Self = Panicky(NONE);
    fn bits(self) -> u64 {
        self.0.bits()
    }
    fn from_bits(bits: u64) -> Self {
        Panicky(W::from_bits(bits))
    }
    fn pointer(kind: u16, addr: u64) -> Self {
        assert!(!BREAK.get(), "on purpose");
        Panicky(W::pointer(kind, addr))
    }
    fn addr(self) -> Option<u64> {
        self.0.addr()
    }
}

/// Runs itself in a child process, which catches the panic and would carry on with a half-moved heap.
#[test]
#[cfg_attr(miri, ignore = "Miri cannot start a process")]
fn a_panic_in_a_scavenge_aborts() {
    const CHILD: &str = "SG_HEAP_PANIC_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let heap: Heap<Panicky> = Heap::new(Config::default());
        let scope = heap.scope();
        scope.alloc(0, 1).unwrap();
        BREAK.set(true);
        assert!(panics(|| heap.scavenge()));
        return;
    }
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["a_panic_in_a_scavenge_aborts", "--exact", "--nocapture"])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&child.stderr);
    assert!(!child.status.success() && stderr.contains("panic during a collection"), "{child:?}");
}
