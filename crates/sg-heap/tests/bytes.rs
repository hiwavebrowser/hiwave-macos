//! Bytes objects: what they hold, where their memory goes, and callers that are wrong about them.
//! Run with `cargo test -p sg-heap --test bytes`; Miri: `cargo +nightly miri test -p sg-heap --test bytes`.

mod common;

use common::{int, NONE, W};
use sg_heap::{BytesInfo, Config, Heap, Local, OutOfMemory, Scope};
use std::panic::{catch_unwind, AssertUnwindSafe};

const KIND: u16 = 7;
/// The most that is kept in the object: 64 KiB less its six words.
const INLINE: u64 = (64 << 10) - 48;

/// Collects at every allocation, so what can move does.
fn moving() -> Heap<W> {
    Heap::new(Config { nursery_bytes: 4096, stress: 1, ..Config::default() })
}

fn quiet() -> Heap<W> {
    Heap::new(Config { nursery_bytes: 4096, stress: u32::MAX, ..Config::default() })
}

fn all(scope: &Scope<W>, bytes: Local) -> Vec<u8> {
    let length = scope.heap().bytes_info(scope.get(bytes)).unwrap().length;
    scope.heap().lend_bytes(scope.get(bytes), 0, length, <[u8]>::to_vec).unwrap()
}

/// Writes 1, 2, 3 and so on from the start.
fn count_up(scope: &Scope<W>, bytes: Local, count: u8) {
    for i in 0..count {
        assert!(scope.heap().write_bytes(scope.get(bytes), u64::from(i), [i + 1]));
    }
}

#[test]
fn bytes_are_zero_and_then_what_was_written() {
    let heap = moving();
    let scope = heap.scope();
    for (length, maximum) in [(24, None), (24, Some(24)), (24, Some(1 << 40)), (INLINE, None), (INLINE + 1, None)] {
        let made = scope.alloc_bytes(KIND, length, maximum).unwrap();
        assert_eq!(scope.kind(made), KIND);
        assert_eq!(heap.bytes_info(scope.get(made)), Some(BytesInfo { length, maximum, detached: false }));
        assert_eq!(heap.lend_bytes(scope.get(made), 0, length, |all| all.iter().all(|&b| b == 0)), Some(true));
        assert!(heap.write_bytes(scope.get(made), 3, 0x0102_0304_u32.to_le_bytes()));
        assert!(heap.write_bytes(scope.get(made), length - 8, f64::to_le_bytes(-1.5)));
        // Whatever moves has moved, and is old in the end.
        for _ in 0..3 {
            scope.alloc(1, 1).unwrap();
        }
        let made = scope.get(made);
        assert_eq!(heap.read_bytes(made, 3).map(u32::from_le_bytes), Some(0x0102_0304));
        assert_eq!(heap.read_bytes(made, 4).map(u16::from_le_bytes), Some(0x0203));
        assert_eq!(heap.read_bytes(made, length - 8).map(f64::from_le_bytes), Some(-1.5));
    }
}

#[test]
fn an_empty_one_has_no_bytes() {
    let heap = moving();
    let scope = heap.scope();
    for maximum in [None, Some(0), Some(8)] {
        let made = scope.alloc_bytes(KIND, 0, maximum).unwrap();
        assert!(all(&scope, made).is_empty());
        assert_eq!(heap.read_bytes::<1>(scope.get(made), 0), None);
        assert_eq!(heap.lend_bytes_mut(scope.get(made), 0, 0, |bytes| bytes.len()), Some(0));
    }
}

/// Each caller here has the length or the place wrong. Nothing is read, and nothing is written.
#[test]
fn a_caller_with_a_wrong_length_or_place_gets_nothing() {
    let heap = moving();
    let scope = heap.scope();
    for (length, maximum) in [(16, None), (16, Some(4096)), (INLINE + 9, None)] {
        let made = scope.alloc_bytes(KIND, length, maximum).unwrap();
        let other = scope.alloc_bytes(KIND, 64, None).unwrap();
        let (value, other) = (scope.get(made), scope.get(other));
        for at in [length, length - 7, length + 1, length + 4096, 1 << 32, 1 << 48, u64::MAX - 7, u64::MAX] {
            assert_eq!(heap.read_bytes::<8>(value, at), None, "read at {at}");
            assert!(!heap.write_bytes(value, at, [255; 8]), "write at {at}");
            assert_eq!(heap.lend_bytes(value, at, 8, <[u8]>::len), None, "lend at {at}");
            assert_eq!(heap.lend_bytes_mut(value, at, 8, |bytes| bytes.fill(255)), None, "lend to a writer at {at}");
            assert!(!heap.copy_bytes((value, at), (other, 0), 8), "copy from {at}");
            assert!(!heap.copy_bytes((other, 0), (value, at), 8), "copy to {at}");
        }
        for count in [length + 1, 1 << 32, u64::MAX] {
            assert_eq!(heap.lend_bytes(value, 0, count, <[u8]>::len), None);
            assert_eq!(heap.lend_bytes(value, 1, count, <[u8]>::len), None);
            assert!(!heap.copy_bytes((value, 0), (other, 0), count));
        }
        assert!(all(&scope, made).iter().all(|&b| b == 0));
    }
}

#[test]
fn a_length_that_went_stale_is_refused() {
    let heap = moving();
    let scope = heap.scope();
    let made = scope.alloc_bytes(KIND, 100, Some(200)).unwrap();
    assert_eq!(scope.set_bytes_length(made, 10), Ok(true));
    assert_eq!(heap.read_bytes::<1>(scope.get(made), 10), None, "there is memory, but it is past the length");
    assert!(!heap.write_bytes(scope.get(made), 9, [1, 1]));
    assert!(heap.detach_bytes(scope.get(made)));
    assert_eq!(heap.read_bytes::<1>(scope.get(made), 0), None);
}

/// The heap's own words, and the bytes, are out of reach of the methods for other objects, and the other way round.
#[test]
fn another_sort_of_object_is_refused() {
    let heap = quiet();
    let scope = heap.scope();
    let bytes = scope.alloc_bytes(KIND, 64, None).unwrap();
    let value = scope.get(bytes);
    assert_eq!((heap.read_slot(value, 0), heap.read_data(value, 0)), (None, None));
    assert!(!heap.write_slot(value, 0, int(1)) && !heap.write_data(value, 0, u64::MAX));
    assert_eq!(heap.lend_units(value, 0, 4, <[u16]>::len), None);
    let (slots, data) = (scope.alloc(KIND, 8).unwrap(), scope.alloc_data(KIND, 8).unwrap());
    for other in [scope.get(slots), scope.get(data), int(3), NONE] {
        assert_eq!(heap.bytes_info(other), None);
        assert_eq!(heap.read_bytes::<1>(other, 0), None);
        assert!(!heap.write_bytes(other, 0, [1]) && !heap.detach_bytes(other));
        assert_eq!(heap.lend_bytes(other, 0, 0, <[u8]>::len), None);
        assert!(!heap.copy_bytes((other, 0), (value, 0), 0) && !heap.copy_bytes((value, 0), (other, 0), 0));
    }
    assert_eq!(scope.set_bytes_length(slots, 0), Ok(false));
    assert_eq!(scope.transfer_bytes(data, 0, None).map(|made| made.is_none()), Ok(true));
}

#[test]
fn a_length_changes_up_to_the_maximum_and_no_further() {
    let heap = moving();
    let scope = heap.scope();
    let made = scope.alloc_bytes(KIND, 4, Some(100)).unwrap();
    count_up(&scope, made, 4);
    let lengths = |length| scope.set_bytes_length(made, length);
    assert_eq!(lengths(10), Ok(true));
    assert_eq!(all(&scope, made), [1, 2, 3, 4, 0, 0, 0, 0, 0, 0]);
    assert_eq!(lengths(2), Ok(true));
    assert_eq!(lengths(5), Ok(true));
    assert_eq!(all(&scope, made), [1, 2, 0, 0, 0], "what was cut off does not come back");
    for wrong in [101, 1 << 40, 1 << 62, 1 << 63, u64::MAX] {
        assert_eq!(lengths(wrong), Ok(false));
        assert_eq!(all(&scope, made), [1, 2, 0, 0, 0]);
    }
    assert_eq!((lengths(100), all(&scope, made).len()), (Ok(true), 100));
    assert_eq!((lengths(0), all(&scope, made).len()), (Ok(true), 0));
    assert_eq!((lengths(1), all(&scope, made)), (Ok(true), vec![0]));
    let fixed = scope.alloc_bytes(KIND, 4, None).unwrap();
    for length in [0, 4, 5] {
        assert_eq!(scope.set_bytes_length(fixed, length), Ok(false), "made with a fixed length");
    }
    assert_eq!(scope.alloc_bytes(KIND, 5, Some(4)).err(), Some(OutOfMemory));
    assert_eq!(scope.alloc_bytes(KIND, 0, Some(u64::MAX)).err(), Some(OutOfMemory));
}

#[test]
fn growing_step_by_step_copies_seldom() {
    let heap = quiet();
    let scope = heap.scope();
    let made = scope.alloc_bytes(KIND, 1, Some(1 << 30)).unwrap();
    let before = heap.counters().allocated_bytes;
    for length in 2..=2048 {
        assert_eq!(scope.set_bytes_length(made, length), Ok(true));
    }
    let taken = heap.counters().allocated_bytes - before;
    assert_eq!(taken, 2 * 2048 - 2, "2 + 4 + ... + 2048 bytes");
    assert!(heap.old_mapped_bytes() < (256 << 10) + 4096, "the maximum is only a number");
}

#[test]
fn detaching_gives_the_memory_back_at_once() {
    let heap = quiet();
    let scope = heap.scope();
    let made = scope.alloc_bytes(KIND, 1 << 20, None).unwrap();
    let held = (heap.used_bytes(), heap.old_mapped_bytes());
    assert!(heap.detach_bytes(scope.get(made)));
    assert_eq!((held.0 - heap.used_bytes(), held.1 - heap.old_mapped_bytes()), (1 << 20, 1 << 20));
    let info = heap.bytes_info(scope.get(made));
    assert_eq!(info, Some(BytesInfo { length: 0, maximum: None, detached: true }));
    assert!(!heap.detach_bytes(scope.get(made)), "only once");
    let small = scope.alloc_bytes(KIND, 8, None).unwrap();
    let grows = scope.alloc_bytes(KIND, 8, Some(64)).unwrap();
    for made in [small, grows] {
        assert!(heap.detach_bytes(scope.get(made)));
        assert!(all(&scope, made).is_empty());
        assert_eq!(scope.set_bytes_length(made, 0), Ok(false));
        assert_eq!(scope.transfer_bytes(made, 0, None).map(|made| made.is_none()), Ok(true));
    }
    heap.collect();
    assert!(heap.bytes_info(scope.get(grows)).unwrap().detached);
}

#[test]
fn a_transfer_takes_the_bytes_along() {
    let heap = moving();
    let scope = heap.scope();
    for (maximum, long) in [(None, 6), (Some(64), 6), (None, INLINE + 100)] {
        for (to, wanted) in
            [(6, None), (3, None), (0, None), (9, None), (9, Some(20)), (6, Some(6)), (INLINE + 60, None)]
        {
            let old = scope.alloc_bytes(KIND, long, maximum).unwrap();
            count_up(&scope, old, 6);
            let new = scope.transfer_bytes(old, to, wanted).unwrap().expect("it is not detached");
            assert!(heap.bytes_info(scope.get(old)).unwrap().detached);
            assert_eq!(
                heap.bytes_info(scope.get(new)),
                Some(BytesInfo { length: to, maximum: wanted, detached: false })
            );
            assert_eq!(scope.kind(new), KIND);
            let bytes = all(&scope, new);
            let expected = |i: usize| if i < 6 { i as u8 + 1 } else { 0 };
            assert!(bytes.iter().enumerate().all(|(i, &b)| b == expected(i)), "{long} bytes to {to}");
        }
    }
}

#[test]
fn a_block_changes_hands_without_a_copy() {
    let heap = quiet();
    let scope = heap.scope();
    let old = scope.alloc_bytes(KIND, 1 << 20, None).unwrap();
    assert!(heap.write_bytes(scope.get(old), (1 << 20) - 5, [9; 5]));
    let place = |bytes| heap.lend_bytes(scope.get(bytes), 0, 1, |b| b.as_ptr().addr());
    let (at, held) = (place(old), heap.counters().allocated_bytes);
    let new = scope.transfer_bytes(old, (1 << 20) - 2, Some(1 << 21)).unwrap().unwrap();
    assert_eq!(place(new), at);
    assert!(heap.counters().allocated_bytes - held < 1000);
    // The two bytes cut off do not come back.
    assert_eq!(scope.set_bytes_length(new, 1 << 20), Ok(true));
    assert_eq!(heap.read_bytes(scope.get(new), (1 << 20) - 6), Some([0, 9, 9, 9, 0, 0]));
    // A small rest does not keep the large block.
    let rest = scope.transfer_bytes(new, 100, None).unwrap().unwrap();
    assert_eq!(all(&scope, rest).len(), 100);
    assert!(heap.used_bytes() < 1000);
}

#[test]
fn a_dead_object_takes_its_block_along_and_a_live_one_keeps_it() {
    let heap = quiet();
    let scope = heap.scope();
    let kept = scope.alloc_bytes(KIND, 100_000, None).unwrap();
    let grows = scope.alloc_bytes(KIND, 10, Some(100_000)).unwrap();
    count_up(&scope, kept, 5);
    count_up(&scope, grows, 5);
    heap.collect();
    let before = (heap.used_bytes(), heap.old_mapped_bytes());
    {
        let inner = scope.child();
        inner.alloc_bytes(KIND, 200_000, None).unwrap();
        inner.alloc_bytes(KIND, 300, Some(100_000)).unwrap();
        assert!(heap.used_bytes() >= before.0 + 200_300);
        heap.collect();
        assert!(heap.used_bytes() >= before.0 + 200_300, "they are still in handles");
    }
    let swept = heap.counters().bytes_swept;
    heap.collect();
    assert_eq!((heap.used_bytes(), heap.old_mapped_bytes()), before);
    assert!(heap.counters().bytes_swept - swept >= 200_300);
    assert_eq!(all(&scope, kept)[..6], [1, 2, 3, 4, 5, 0]);
    assert_eq!(all(&scope, grows), [1, 2, 3, 4, 5, 0, 0, 0, 0, 0]);
}

/// An object made where a dead one with a block was has nothing of it.
#[test]
fn a_cell_used_again_starts_without_a_block() {
    let heap = quiet();
    let scope = heap.scope();
    let mut last = 0;
    for round in 0..4 {
        let inner = scope.child();
        let made = inner.alloc_bytes(KIND, 50 + round, Some(1000)).unwrap();
        assert!(all(&inner, made).iter().all(|&b| b == 0));
        assert!(heap.write_bytes(inner.get(made), 0, [255; 50]));
        drop(inner);
        heap.collect();
        assert!(round == 0 || heap.used_bytes() == last);
        last = heap.used_bytes();
    }
    assert_eq!(last, 0);
}

#[test]
fn blocks_count_against_the_limit_and_a_refusal_changes_nothing() {
    const LIMIT: usize = 1 << 20;
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, max_old_bytes: LIMIT, ..Config::default() });
    let scope = heap.scope();
    assert_eq!(scope.alloc_bytes(KIND, 1 << 21, None).err(), Some(OutOfMemory));
    assert_eq!(scope.alloc_bytes(KIND, 1 << 60, None).err(), Some(OutOfMemory));
    let half = scope.alloc_bytes(KIND, 500_000, None).unwrap();
    count_up(&scope, half, 9);
    let grows = scope.alloc_bytes(KIND, 9, Some(1 << 40)).unwrap();
    count_up(&scope, grows, 9);
    let held = heap.used_bytes();
    assert_eq!(scope.set_bytes_length(grows, 1 << 20), Err(OutOfMemory));
    assert_eq!(scope.transfer_bytes(half, 600_000, None).err(), Some(OutOfMemory));
    assert_eq!(scope.transfer_bytes(half, 5, Some(4)).err(), Some(OutOfMemory));
    assert_eq!(all(&scope, grows), [1, 2, 3, 4, 5, 6, 7, 8, 9]);
    assert_eq!(heap.bytes_info(scope.get(half)).map(|info| (info.length, info.detached)), Some((500_000, false)));
    assert_eq!(all(&scope, half)[..10], [1, 2, 3, 4, 5, 6, 7, 8, 9, 0]);
    // Twice the room no longer fits, the length asked for does.
    assert_eq!(scope.set_bytes_length(grows, 100_000), Ok(true));
    assert_eq!(scope.set_bytes_length(grows, 110_000), Ok(true));
    assert_eq!(scope.set_bytes_length(grows, 100), Ok(true));
    heap.collect();
    assert!(heap.used_bytes() - held < 120_000);
    // What is dead makes room.
    for _ in 0..20 {
        scope.child().alloc_bytes(KIND, 100_000, None).unwrap();
    }
}

#[test]
fn copies_overlap_as_if_there_were_a_third_place() {
    let heap = quiet();
    let scope = heap.scope();
    for maximum in [None, Some(8)] {
        let made = scope.alloc_bytes(KIND, 8, maximum).unwrap();
        count_up(&scope, made, 8);
        let value = scope.get(made);
        assert!(heap.copy_bytes((value, 0), (value, 2), 5));
        assert_eq!(all(&scope, made), [1, 2, 1, 2, 3, 4, 5, 8]);
        assert!(heap.copy_bytes((value, 3), (value, 1), 5));
        assert_eq!(all(&scope, made), [1, 2, 3, 4, 5, 8, 5, 8]);
        let other = scope.alloc_bytes(KIND, 3, None).unwrap();
        assert!(heap.copy_bytes((scope.get(made), 4), (scope.get(other), 0), 3));
        assert_eq!(all(&scope, other), [5, 8, 5]);
    }
}

#[test]
fn nothing_else_touches_what_is_lent() {
    let heap = quiet();
    let scope = heap.scope();
    let made = scope.alloc_bytes(KIND, 4, Some(8)).unwrap();
    let words = scope.alloc_data(KIND, 1).unwrap();
    let value = scope.get(made);
    let refused = |what: &str, run: &dyn Fn()| {
        let error = catch_unwind(AssertUnwindSafe(run)).expect_err(what);
        let text = error.downcast_ref::<String>().map(String::as_str);
        let message = text.or_else(|| error.downcast_ref::<&str>().copied()).unwrap_or_default();
        assert!(message.contains("lent"), "{what}: {message}");
    };
    let while_lent = || {
        refused("allocate", &|| assert!(scope.alloc_bytes(KIND, 1, None).is_ok()));
        refused("collect", &|| heap.collect());
        refused("write", &|| assert!(heap.write_bytes(value, 0, [1])));
        refused("write a word", &|| scope.set_data(words, 0, 1));
        refused("copy", &|| assert!(heap.copy_bytes((value, 0), (value, 1), 1)));
        refused("detach", &|| assert!(heap.detach_bytes(value)));
        refused("grow", &|| assert!(scope.set_bytes_length(made, 8).is_ok()));
        refused("shrink", &|| assert!(scope.set_bytes_length(made, 1).is_ok()));
        refused("transfer", &|| assert!(scope.transfer_bytes(made, 4, None).is_ok()));
        refused("lend to a writer", &|| assert!(heap.lend_bytes_mut(value, 0, 1, |_| ()).is_some()));
    };
    let read = heap.lend_bytes(value, 0, 4, |bytes| {
        while_lent();
        assert_eq!(heap.read_bytes(value, 0), Some([0_u8; 4]), "reading is fine");
        assert_eq!(heap.lend_bytes(value, 1, 2, <[u8]>::len), Some(2), "to a second reader too");
        bytes.to_vec()
    });
    assert_eq!(read, Some(vec![0; 4]));
    let written = heap.lend_bytes_mut(value, 0, 4, |bytes| {
        while_lent();
        refused("read", &|| assert!(heap.read_bytes::<1>(value, 0).is_some()));
        refused("lend to a reader", &|| assert!(heap.lend_bytes(value, 0, 1, |_| ()).is_some()));
        bytes.fill(3);
    });
    assert_eq!(written, Some(()));
    // Given back after a panic too.
    let gave_up = catch_unwind(AssertUnwindSafe(|| heap.lend_bytes_mut(value, 0, 4, |_| panic!("a writer's own"))));
    assert!(gave_up.is_err());
    assert_eq!(scope.set_bytes_length(made, 5), Ok(true));
    assert_eq!(all(&scope, made), [3, 3, 3, 3, 0]);
}

#[test]
fn a_shorter_length_gives_memory_back() {
    let heap = quiet();
    let scope = heap.scope();
    let made = scope.alloc_bytes(KIND, 1 << 20, Some(1 << 20)).unwrap();
    count_up(&scope, made, 9);
    let empty = heap.old_mapped_bytes() - (1 << 20);
    let held = |length| {
        assert_eq!(scope.set_bytes_length(made, length), Ok(true));
        assert_eq!(all(&scope, made)[..9], [1, 2, 3, 4, 5, 6, 7, 8, 9]);
        heap.old_mapped_bytes() - empty
    };
    assert_eq!(held((1 << 19) + 1), 1 << 20, "less than half is kept");
    assert_eq!(held(1 << 19), 1 << 20, "as is a small step at the half");
    assert_eq!(held(1 << 18), 1 << 18);
    assert_eq!(held((1 << 18) + 1), 1 << 19);
    let taken = heap.counters().allocated_bytes;
    for _ in 0..50 {
        held(1 << 18);
        held((1 << 18) + 1);
    }
    assert_eq!(heap.counters().allocated_bytes, taken, "no step up and down copies");
    assert_eq!(held(100), 100);
    assert_eq!(scope.set_bytes_length(made, 0), Ok(true));
    assert_eq!(heap.old_mapped_bytes(), empty);
    assert_eq!(scope.set_bytes_length(made, 10), Ok(true));
    assert_eq!(all(&scope, made), [0; 10]);
}

#[test]
fn growing_near_the_limit_copies_seldom() {
    const LIMIT: usize = 1 << 20;
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, max_old_bytes: LIMIT, ..Config::default() });
    let scope = heap.scope();
    let made = scope.alloc_bytes(KIND, 300_000, Some(1 << 30)).unwrap();
    let before = heap.counters();
    let mut length = 300_000;
    while scope.set_bytes_length(made, length + 100) == Ok(true) {
        length += 100;
    }
    let after = heap.counters();
    assert!(length > 390_000, "{length}");
    assert!(after.allocated_bytes - before.allocated_bytes < 2 * LIMIT as u64, "{after:?}");
    assert!(after.collections_old - before.collections_old < 10, "{after:?}");
    assert_eq!(heap.bytes_info(scope.get(made)).unwrap().length, length);
    // There is memory left for others.
    assert!(scope.alloc_bytes(KIND, 100_000, None).is_ok());
}

#[test]
fn all_maximums_together_have_a_limit() {
    const MOST: u64 = 1 << 40;
    for stress in [0, 1] {
        let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, stress, ..Config::default() });
        let scope = heap.scope();
        let with = |maximum| scope.alloc_bytes(KIND, 8, Some(maximum));
        assert_eq!(with(MOST + 1).err(), Some(OutOfMemory));
        let most = with(MOST - 100).unwrap();
        count_up(&scope, most, 8);
        let rest = with(100).unwrap();
        assert_eq!(with(8).err(), Some(OutOfMemory));
        assert!(scope.alloc_bytes(KIND, 100_000, None).is_ok(), "one without a maximum is not counted");
        // A transfer needs room only for what its maximum is larger by.
        assert_eq!(scope.transfer_bytes(rest, 8, Some(101)).err(), Some(OutOfMemory));
        assert!(!heap.bytes_info(scope.get(rest)).unwrap().detached);
        let rest = scope.transfer_bytes(rest, 100, Some(100)).unwrap().unwrap();
        let most = scope.transfer_bytes(most, 8, Some(MOST - 100)).unwrap().unwrap();
        assert_eq!(all(&scope, most), [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(with(8).err(), Some(OutOfMemory));
        // One that is made fixed, detached or dropped no longer counts.
        let fixed = scope.transfer_bytes(rest, 100, None).unwrap().unwrap();
        let rest = with(100).unwrap();
        assert_eq!(with(8).err(), Some(OutOfMemory));
        assert!(heap.detach_bytes(scope.get(rest)) && heap.detach_bytes(scope.get(fixed)));
        for _ in 0..5 {
            assert!(scope.child().alloc_bytes(KIND, 0, Some(100)).is_ok());
        }
        assert!(heap.detach_bytes(scope.get(most)));
        assert!(with(MOST).is_ok());
    }
}

/// The same steps on bytes objects and on plain vectors.
#[test]
fn random_steps_do_what_they_do_to_vectors() {
    let steps = if cfg!(miri) { 300 } else { 20_000 };
    for stress in [0, 1, 7] {
        let heap: Heap<W> =
            Heap::new(Config { nursery_bytes: 4096, stress, max_old_bytes: 64 << 20, ..Config::default() });
        let scope = heap.scope();
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64 + u64::from(stress);
        let mut next = |below: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % below
        };
        // A slot for each, so that what is replaced is dropped.
        let table = scope.alloc(1, 8).unwrap();
        let mut plain: Vec<(Vec<u8>, Option<u64>, bool)> = Vec::new();
        for i in 0..8 {
            let each = scope.child();
            let made = each.alloc_bytes(KIND, 0, None).unwrap();
            each.store(table, i, made);
            plain.push((Vec::new(), None, false));
        }
        for _ in 0..steps {
            let each = scope.child();
            let i = next(8) as usize;
            let object = each.load(table, i as u32);
            let small = if next(20) == 0 { 100_000 } else { 200 };
            let length = next(small);
            let maximum = (next(2) == 0).then(|| length + next(300));
            let model = &mut plain[i];
            match next(6) {
                0 => {
                    let made = each.alloc_bytes(KIND, length, maximum).unwrap();
                    each.store(table, i as u32, made);
                    *model = (vec![0; length as usize], maximum, false);
                }
                1 | 2 => {
                    let can = !model.2 && model.1.is_some_and(|most| length <= most);
                    assert_eq!(each.set_bytes_length(object, length), Ok(can));
                    if can {
                        model.0.resize(length as usize, 0);
                    }
                }
                3 => match each.transfer_bytes(object, length, maximum).unwrap() {
                    Some(made) => {
                        assert!(!model.2);
                        assert!(heap.bytes_info(each.get(object)).unwrap().detached);
                        each.store(table, i as u32, made);
                        model.0.resize(length as usize, 0);
                        model.1 = maximum;
                    }
                    None => assert!(model.2),
                },
                4 if next(4) == 0 => {
                    assert_eq!(heap.detach_bytes(each.get(object)), !model.2);
                    *model = (Vec::new(), model.1.map(|_| 0), true);
                }
                _ => {
                    let at = next(220);
                    let value = next(u64::MAX).to_le_bytes();
                    let there = at + 8 <= model.0.len() as u64;
                    assert_eq!(heap.write_bytes(each.get(object), at, value), there);
                    if there {
                        model.0[at as usize..at as usize + 8].copy_from_slice(&value);
                    }
                }
            }
            let (bytes, maximum, detached) = &plain[i];
            let now = each.load(table, i as u32);
            let info = BytesInfo { length: bytes.len() as u64, maximum: *maximum, detached: *detached };
            assert_eq!(heap.bytes_info(each.get(now)), Some(info));
            assert_eq!(&all(&each, now), bytes);
        }
    }
}
