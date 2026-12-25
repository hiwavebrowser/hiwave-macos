//! What an object store needs from the heap: roots it keeps itself, access by raw value, payloads the collector
//! does not read, and the shape word. Run with `cargo test -p sg-heap`, and under Miri with
//! `cargo +nightly miri test -p sg-heap`.

mod common;

use common::{int, NONE, W};
use sg_heap::{Config, Heap, RootSource, Word, STRING};
use std::cell::Cell;
use std::rc::Rc;

/// Collects before every allocation and poisons what it frees.
fn stressed() -> Heap<W> {
    Heap::new(Config { nursery_bytes: 512, stress: 1, ..Config::default() })
}

/// A register stack outside the heap.
struct Registers(Vec<Cell<W>>);

impl RootSource<W> for Registers {
    fn visit(&self, visit: &mut dyn FnMut(W) -> W) {
        self.0.iter().for_each(|cell| cell.set(visit(cell.get())));
    }
}

fn registers(heap: &Heap<W>, count: usize) -> Rc<Registers> {
    let registers = Rc::new(Registers((0..count).map(|_| Cell::new(NONE)).collect()));
    heap.set_root_source(registers.clone());
    registers
}

#[test]
fn an_outside_root_keeps_its_object_and_is_rewritten() {
    let heap = stressed();
    let registers = registers(&heap, 2);
    {
        let scope = heap.scope();
        let object = scope.alloc(7, 2).unwrap();
        scope.store_immediate(object, 1, int(42));
        registers.0[0].set(scope.get(object));
        registers.0[1].set(scope.get(object));
    }
    let before = registers.0[0].get();
    for round in 0..4 {
        heap.collect();
        let value = registers.0[0].get();
        assert_eq!(registers.0[1].get(), value, "one object, one address");
        assert_eq!(heap.read_slot(value, 1), Some(int(42)), "round {round}");
    }
    assert_ne!(registers.0[0].get(), before);
    registers.0.iter().for_each(|cell| cell.set(NONE));
    heap.collect();
    assert_eq!(heap.used_bytes(), 0);
}

#[test]
fn a_raw_value_reads_and_writes_the_object_it_points_at() {
    let heap = stressed();
    let registers = registers(&heap, 2);
    {
        let scope = heap.scope();
        registers.0[0].set(scope.get(scope.alloc(1, 1).unwrap()));
        registers.0[1].set(scope.get(scope.alloc(2, 3).unwrap()));
    }
    let (a, b) = (registers.0[0].get(), registers.0[1].get());
    assert_eq!((heap.kind_of(b), heap.slots_of(b)), (Some(2), Some(3)));
    assert!(heap.write_slot(a, 0, b));
    assert_eq!(heap.read_slot(a, 0), Some(b));
    assert_eq!(heap.read_slot(a, 1), None, "past the end");
    assert!(!heap.write_slot(a, 1, int(1)));
    assert!(!heap.write_slot(int(5), 0, int(1)), "not a pointer");
}

#[test]
fn a_value_that_points_at_no_object_is_refused() {
    let heap = stressed();
    let registers = registers(&heap, 1);
    let scope = heap.scope();
    let object = scope.alloc(1, 2).unwrap();
    let stale = scope.get(object);
    registers.0[0].set(stale);
    heap.collect();
    let live = registers.0[0].get();
    let address = live.addr().unwrap();
    // The address it moved from, the middle of an object, and memory that is not the heap's.
    for bad in [stale, W::pointer(0, address + 8), W::pointer(0, 0x1000)] {
        assert_eq!((heap.kind_of(bad), heap.read_slot(bad, 0)), (None, None), "{bad:?}");
        assert!(!heap.write_slot(bad, 0, int(1)));
        assert!(!heap.write_slot(live, 0, bad), "nor is it stored");
        assert!(scope.checked(bad).is_none(), "nor rooted");
    }
    let rooted = scope.checked(live).unwrap();
    assert_eq!(scope.get(rooted), live);
}

#[test]
fn objects_in_the_old_space_and_large_ones_are_reached_by_value_until_they_die() {
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 512, stress: u32::MAX, ..Config::default() });
    let registers = registers(&heap, 2);
    {
        let scope = heap.scope();
        registers.0[0].set(scope.get(scope.alloc(3, 2).unwrap()));
        registers.0[1].set(scope.get(scope.alloc(4, 10_000).unwrap()));
    }
    heap.scavenge();
    heap.scavenge();
    let (small, large) = (registers.0[0].get(), registers.0[1].get());
    assert_eq!((heap.kind_of(small), heap.kind_of(large)), (Some(3), Some(4)));
    registers.0.iter().for_each(|cell| cell.set(NONE));
    heap.collect();
    assert_eq!((heap.kind_of(small), heap.kind_of(large)), (None, None));
}

#[test]
fn a_data_object_is_not_scanned_and_keeps_its_bits() {
    let heap = stressed();
    let scope = heap.scope();
    let other = scope.alloc(1, 1).unwrap();
    // The bits of a pointer value: kept as bits, not followed and not rewritten.
    let bits = scope.get(other).bits();
    let text = scope.alloc_data(STRING, 2).unwrap();
    scope.set_data(text, 0, bits);
    scope.set_data(text, 1, u64::MAX);
    heap.collect();
    heap.collect();
    assert_eq!((scope.data(text, 0), scope.data(text, 1)), (bits, u64::MAX));
    let value = scope.get(text);
    assert_eq!((heap.read_data(value, 0), heap.read_data(value, 2)), (Some(bits), None));
    assert!(heap.write_data(value, 1, 5));
    assert_eq!(scope.data(text, 1), 5);
    // Data is never read as values, nor values as data.
    assert_eq!(heap.read_slot(value, 0), None);
    assert!(!heap.write_slot(value, 0, int(1)));
    let plain = scope.get(other);
    assert_eq!(heap.read_data(plain, 0), None);
    assert!(!heap.write_data(plain, 0, 1));
}

#[test]
fn the_shape_word_moves_with_the_object() {
    let heap = stressed();
    let scope = heap.scope();
    let object = scope.alloc(1, 1).unwrap();
    assert_eq!(scope.shape(object), 0);
    scope.set_shape(object, 0xABCD);
    heap.collect();
    heap.collect();
    heap.collect();
    assert_eq!(scope.shape(object), 0xABCD);
    let value = scope.get(object);
    assert_eq!(heap.shape_of(value), Some(0xABCD));
    assert!(heap.set_shape_of(value, 7));
    assert_eq!(scope.shape(object), 7);
}

#[test]
fn a_young_object_that_only_a_dead_old_one_held_is_refused_after_a_full_collection() {
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 512, stress: u32::MAX, ..Config::default() });
    let registers = registers(&heap, 3);
    let new = |kind| {
        let scope = heap.scope();
        let value = scope.get(scope.alloc(kind, 1).unwrap());
        value
    };
    registers.0[0].set(new(1));
    registers.0[1].set(new(2));
    heap.scavenge();
    heap.scavenge();
    // Where the first survivor of the next scavenge but one will be.
    registers.0[2].set(new(3));
    heap.scavenge();
    let there = registers.0[2].get();
    registers.0[2].set(NONE);
    heap.scavenge();
    let (holder, held) = (registers.0[0].get(), registers.0[1].get());
    let young = new(3);
    assert!(heap.write_slot(holder, 0, young) && heap.write_slot(young, 0, held));
    registers.0.iter().for_each(|cell| cell.set(NONE));
    // The scavenge copies the young object, because the dead holder is still remembered; the sweep then frees what
    // it points at.
    heap.collect();
    assert_eq!((heap.kind_of(there), heap.read_slot(there, 0)), (None, None));
}
