//! The bytes behind an `ArrayBuffer`, in the stand-in store, against plain vectors.
mod every_store;

use every_store::{against_vectors, maximums_of};
use sg_vm::model::Model;
use sg_vm::{BytesInfo, Halt, OutOfMemory, Store, Vm, Word};
use std::sync::atomic::AtomicU64;
use std::sync::Arc;

#[test]
fn bytes_do_what_vectors_would() {
    for seed in 1..=20 {
        against_vectors(&Model::new(64, 0), seed, 1000);
        against_vectors(&Model::new(64, 1), seed, 500);
    }
}

#[test]
fn what_there_is_no_memory_for_is_refused_and_changes_nothing() {
    let store = Model::new(64, 0);
    let cell = &store.registers()[0];
    store.set_top(1);
    assert_eq!(store.new_bytes(1 << 33, None), Err(OutOfMemory));
    assert_eq!(store.new_bytes(u64::MAX, Some(u64::MAX)), Err(OutOfMemory));
    cell.set(store.new_bytes(4, Some(1 << 34)).expect("a maximum takes no memory"));
    assert!(store.write_bytes(cell.get(), 0, [1, 2, 3, 4]));
    assert_eq!(store.set_bytes_length(cell, 1 << 33), Err(OutOfMemory));
    assert_eq!(store.transfer_bytes(cell, 1 << 33, None), Err(OutOfMemory));
    assert_eq!(store.read_bytes(cell.get(), 0), Some([1, 2, 3, 4]));
    assert_eq!(store.bytes_info(cell.get()), BytesInfo { length: 4, maximum: Some(1 << 34), detached: false });
}

/// Dropped ones make room for others, though they are few objects.
#[test]
fn dropped_bytes_are_collected() {
    let store = Model::new(64, 0);
    for _ in 0..200 {
        store.new_bytes(100 << 20, None).expect("the ones before are garbage");
    }
    assert!(store.collections() > 0);
}

/// Maximums take no memory, but all of them together have a limit. Dropped and detached ones no longer count.
#[test]
fn maximums_have_a_limit_together() {
    // Also with a collection at every allocation: it counts anew, and must not miss what is just being made.
    for stress in [0, 1] {
        maximums_of(&Model::new(4096, stress));
    }
}

/// Each can take a collection, so a program that does nothing else still stops when it is told to.
#[test]
fn what_makes_or_changes_bytes_looks_at_the_interrupt_word() {
    let mut vm = Vm::new(Model::new(4096, 0)).expect("an empty heap has room");
    for word in [1, 7] {
        vm.set_interrupt(Arc::new(AtomicU64::new(word)), 7);
        let cx = vm.scope();
        let bytes = cx.new_bytes(4, Some(8));
        if word == 7 {
            assert_eq!(bytes.err(), Some(Halt::Interrupted));
            assert_eq!(cx.new_bytes(1 << 40, None).err(), Some(Halt::Interrupted));
            continue;
        }
        let bytes = bytes.expect("not told to stop").expect("room");
        assert_eq!(cx.set_bytes_length(bytes, 6), Ok(true));
        assert!(cx.new_bytes(1 << 40, None).expect("not told to stop").is_none());
        assert!(cx.transfer_bytes(bytes, 6, None).expect("not told to stop").is_some());
    }
}
