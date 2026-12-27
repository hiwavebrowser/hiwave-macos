//! Host-data objects with queued finalization, zero-copy Rust byte takeover, and the external buffer byte limit.
//! Run with `cargo test -p sg-heap --test host_and_bytes`; Miri: `cargo +nightly miri test -p sg-heap --test host_and_bytes`.

mod common;

use common::{int, NONE, W};
use sg_heap::{BytesInfo, Config, Heap, OutOfMemory};
use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;

const KIND: u16 = 9;

struct Tracked {
    id: u32,
    drops: Rc<Cell<u32>>,
}

impl Drop for Tracked {
    fn drop(&mut self) {
        self.drops.set(self.drops.get() + 1);
    }
}

#[test]
fn host_object_keeps_payload_and_traced_slots_under_stress() {
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, stress: 1, ..Config::default() });
    let drops = Rc::new(Cell::new(0));
    let scope = heap.scope();
    let host = scope.alloc_host(KIND, 3, Box::new(Tracked { id: 42, drops: Rc::clone(&drops) })).unwrap();
    let child = scope.alloc(KIND, 1).unwrap();
    scope.store_immediate(child, 0, int(99));
    // Old host object pointing at young nursery object exercises the write barrier.
    scope.store(host, 0, child);
    scope.set_shape(host, 0x1234_5678);

    // Force repeated collections and promotions.
    for i in 0..8 {
        let tmp = scope.alloc(KIND, 2).unwrap();
        scope.store_immediate(tmp, 0, int(i));
    }

    assert_eq!(drops.get(), 0);
    assert_eq!(heap.pending_finalizers(), 0);
    assert_eq!(scope.shape(host), 0x1234_5678);
    let read_child = scope.load(host, 0);
    assert_eq!(scope.peek(read_child, 0), int(99));
    let id = heap.with_host_data(scope.get(host), |any| any.downcast_ref::<Tracked>().map(|t| t.id));
    assert_eq!(id, Some(Some(42)));
    // Nested read-only borrows of host data are allowed.
    let nested = heap.with_host_data(scope.get(host), |a| {
        heap.with_host_data(scope.get(host), |b| {
            (a.downcast_ref::<Tracked>().unwrap().id, b.downcast_ref::<Tracked>().unwrap().id)
        })
    });
    assert_eq!(nested, Some(Some((42, 42))));
}

#[test]
fn dead_host_payload_is_queued_during_gc_and_dropped_at_safe_point() {
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, stress: u32::MAX, ..Config::default() });
    let drops = Rc::new(Cell::new(0));
    {
        let scope = heap.scope();
        let _dead = scope.alloc_host(KIND, 1, Box::new(Tracked { id: 1, drops: Rc::clone(&drops) })).unwrap();
        let _dead2 = scope.alloc_host(KIND, 1, Box::new(Tracked { id: 2, drops: Rc::clone(&drops) })).unwrap();
    }
    heap.collect();
    // Crucial: payloads are NEVER dropped inside `collect()`; they are queued for safe-point release.
    assert_eq!(drops.get(), 0);
    assert_eq!(heap.pending_finalizers(), 2);

    let released = heap.release_finalized();
    assert_eq!(released, 2);
    assert_eq!(drops.get(), 2);
    assert_eq!(heap.pending_finalizers(), 0);
    assert_eq!(heap.release_finalized(), 0);
}

#[test]
fn finalizer_drop_can_safely_allocate_and_collect_reentrantly() {
    struct Reentrant {
        heap: Rc<Heap<W>>,
        ran: Rc<Cell<bool>>,
    }
    impl Drop for Reentrant {
        fn drop(&mut self) {
            let scope = self.heap.scope();
            let o = scope.alloc(KIND, 2).unwrap();
            scope.store_immediate(o, 0, int(7));
            self.heap.collect();
            self.ran.set(true);
        }
    }

    let heap = Rc::new(Heap::<W>::new(Config { nursery_bytes: 4096, stress: u32::MAX, ..Config::default() }));
    let ran = Rc::new(Cell::new(false));
    {
        let scope = heap.scope();
        let _ = scope.alloc_host(KIND, 0, Box::new(Reentrant { heap: Rc::clone(&heap), ran: Rc::clone(&ran) })).unwrap();
    }
    heap.collect();
    assert!(!ran.get());
    assert_eq!(heap.release_finalized(), 1);
    assert!(ran.get());
}

#[test]
fn take_host_data_and_non_host_rejection_and_loan_guard() {
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, stress: 1, ..Config::default() });
    let drops = Rc::new(Cell::new(0));
    let scope = heap.scope();
    let plain = scope.alloc(KIND, 1).unwrap();
    let data = scope.alloc_data(KIND, 2).unwrap();
    let bytes = scope.alloc_bytes(KIND, 16, None).unwrap();
    for other in [scope.get(plain), scope.get(data), scope.get(bytes), int(5), NONE] {
        assert_eq!(heap.with_host_data(other, |_| 1), None);
        assert!(heap.take_host_data(other).is_none());
    }

    let host = scope.alloc_host(KIND, 1, Box::new(Tracked { id: 7, drops: Rc::clone(&drops) })).unwrap();
    scope.store_immediate(host, 0, int(123));

    // Collecting or allocating while borrowing host data panics cleanly via the loan guard.
    let panicked = catch_unwind(AssertUnwindSafe(|| {
        heap.with_host_data(scope.get(host), |_| {
            heap.collect();
        });
    }));
    assert!(panicked.is_err());

    let taken = heap.take_host_data(scope.get(host)).unwrap();
    assert_eq!(taken.downcast_ref::<Tracked>().unwrap().id, 7);
    assert_eq!(heap.with_host_data(scope.get(host), |_| 1), None);
    assert!(heap.take_host_data(scope.get(host)).is_none());
    // JS slots remain intact after detaching payload.
    assert_eq!(scope.peek(host, 0), int(123));
    drop(taken);
    assert_eq!(drops.get(), 1);
    heap.collect();
    assert_eq!(heap.pending_finalizers(), 0);
}

#[test]
fn take_bytes_moves_rust_vec_without_copy_and_respects_external_limit() {
    let heap: Heap<W> = Heap::new(Config {
        nursery_bytes: 4096,
        max_old_bytes: 64 << 20,
        max_external_bytes: 2048,
        stress: 1,
        ..Config::default()
    });
    let scope = heap.scope();

    // Non-empty Vec with spare capacity (len < cap): zero copy, exact same pointer, slack never exposed.
    let mut vec = Vec::with_capacity(512);
    vec.extend_from_slice(b"hello striped gorilla");
    let orig_ptr = vec.as_ptr() as usize;
    let obj = scope.take_bytes(KIND, vec, Some(1024)).unwrap();
    assert_eq!(
        heap.bytes_info(scope.get(obj)),
        Some(BytesInfo { length: 21, maximum: Some(1024), detached: false })
    );
    assert_eq!(heap.external_bytes(), 512);
    let lent_ptr = heap
        .lend_bytes(scope.get(obj), 0, 21, |s| {
            assert_eq!(s, b"hello striped gorilla");
            s.as_ptr() as usize
        })
        .unwrap();
    assert_eq!(lent_ptr, orig_ptr, "take_bytes must take ownership without copying");

    // Growing past original len allocates a zeroed block without reading uninitialized Vec slack.
    assert_eq!(scope.set_bytes_length(obj, 64), Ok(true));
    assert_eq!(
        heap.lend_bytes(scope.get(obj), 0, 64, |s| {
            assert_eq!(&s[..21], b"hello striped gorilla");
            assert!(s[21..].iter().all(|&b| b == 0));
        }),
        Some(())
    );
    // Shrinking a Vec-backed resizable buffer works and frees memory.
    let vec2 = vec![0xABu8; 400];
    let ptr2 = vec2.as_ptr() as usize;
    let obj2 = scope.take_bytes(KIND, vec2, Some(800)).unwrap();
    assert_eq!(heap.lend_bytes(scope.get(obj2), 0, 400, |s| s.as_ptr() as usize), Some(ptr2));
    assert_eq!(scope.set_bytes_length(obj2, 100), Ok(true));
    assert_eq!(heap.lend_bytes(scope.get(obj2), 0, 100, |s| s.iter().all(|&b| b == 0xAB)), Some(true));

    // Transfer preserves Vec-backed block without copy when length fits.
    let vec3 = vec![7u8; 256];
    let ptr3 = vec3.as_ptr() as usize;
    let obj3 = scope.take_bytes(KIND, vec3, None).unwrap();
    let moved = scope.transfer_bytes(obj3, 200, None).unwrap().unwrap();
    assert_eq!(heap.lend_bytes(scope.get(moved), 0, 200, |s| s.as_ptr() as usize), Some(ptr3));
    assert!(heap.bytes_info(scope.get(obj3)).unwrap().detached);

    // Detaching returns external bytes immediately.
    let before = heap.external_bytes();
    assert!(heap.detach_bytes(scope.get(moved)));
    assert_eq!(heap.external_bytes(), before - 256);

    // Empty Vec works cleanly.
    let empty = scope.take_bytes(KIND, Vec::with_capacity(64), Some(128)).unwrap();
    assert_eq!(heap.bytes_info(scope.get(empty)), Some(BytesInfo { length: 0, maximum: Some(128), detached: false }));

    // External byte limit refuses allocations over cap and hands the Vec back untouched.
    let too_big = vec![3u8; 4096];
    let (err, returned) = match scope.take_bytes(KIND, too_big, None) {
        Ok(_) => panic!("expected OutOfMemory over max_external_bytes"),
        Err(err) => err,
    };
    assert_eq!(err, OutOfMemory);
    assert_eq!(returned.len(), 4096);
    assert!(returned.iter().all(|&b| b == 3));

    // Dead taken-over Vecs are collected to make room under max_external_bytes.
    for _ in 0..8 {
        let child = scope.child();
        let _ = child.take_bytes(KIND, vec![1u8; 512], None).unwrap();
    }
    heap.collect();
    assert!(heap.external_bytes() <= 1024);
}
