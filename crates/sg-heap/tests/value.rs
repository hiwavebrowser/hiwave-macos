//! `Value` in the heap: what the collector must know about its encoding. Run with `cargo test -p sg-heap`.

use sg_heap::{Config, Heap, Word, BIGINT, OBJECT, STRING, SYMBOL};
use sg_value::{Kind, Value};

const TAGS: [(u16, Kind); 4] =
    [(OBJECT, Kind::Object), (STRING, Kind::String), (SYMBOL, Kind::Symbol), (BIGINT, Kind::BigInt)];

#[test]
fn every_kind_and_address_keeps_words_contract() {
    for (tag, want) in TAGS {
        for layout in [0, 1, (1 << 14) - 1] {
            for addr in [0, 8, 0x7FFF_FFFF_FFF8, (1 << 48) - 8] {
                let value = <Value as Word>::pointer(tag | layout, addr);
                assert_eq!((value.kind(), Word::addr(value)), (want, Some(addr)));
                assert_eq!(<Value as Word>::from_bits(Word::bits(value)), value);
            }
        }
    }
    assert_eq!(Word::addr(Value::EMPTY), None);
}

/// Everything that is not a pointer, with the doubles that sit closest to the tags.
fn immediates() -> [Value; 13] {
    [
        Value::undefined(),
        Value::null(),
        Value::hole(),
        Value::bool(true),
        Value::int32(-1),
        Value::int32(i32::MIN),
        Value::from_f64(-0.0),
        Value::from_f64(1.5),
        Value::from_f64(f64::NEG_INFINITY),
        Value::from_f64(f64::NAN),
        Value::from_f64(f64::from_bits(0xFFFD_0000_0000_0008)),
        Value::from_f64(f64::MIN),
        Value::from_f64(f64::from_bits(8)),
    ]
}

#[test]
fn immediates_are_not_addresses_and_survive_collections_bit_for_bit() {
    let values = immediates();
    let heap: Heap<Value> = Heap::new(Config { nursery_bytes: 4096, stress: 1, ..Config::default() });
    let scope = heap.scope();
    let object = scope.alloc(OBJECT, values.len() as u32).unwrap();
    for (i, &value) in values.iter().enumerate() {
        assert_eq!(Word::addr(value), None, "{value:?}");
        scope.store_immediate(object, i as u32, value);
    }
    for _ in 0..3 {
        heap.scavenge();
        for (i, &value) in values.iter().enumerate() {
            assert_eq!(scope.peek(object, i as u32), value);
        }
    }
}

#[test]
fn a_moved_pointer_keeps_its_tag() {
    let heap: Heap<Value> = Heap::new(Config { nursery_bytes: 4096, stress: u32::MAX, ..Config::default() });
    let scope = heap.scope();
    let holder = scope.alloc(OBJECT, 4).unwrap();
    for (i, (tag, _)) in TAGS.into_iter().enumerate() {
        let inner = scope.child();
        let cell = inner.alloc(tag | 5, 1).unwrap();
        inner.store_immediate(cell, 0, Value::int32(i as i32));
        inner.store(holder, i as u32, cell);
    }
    // Copied, then promoted, then left alone.
    for _ in 0..3 {
        heap.scavenge();
        for (i, (tag, want)) in TAGS.into_iter().enumerate() {
            let inner = scope.child();
            let cell = inner.load(holder, i as u32);
            assert_eq!((inner.get(cell).kind(), inner.kind(cell)), (want, tag | 5));
            assert_eq!(inner.peek(cell, 0), Value::int32(i as i32));
        }
    }
}

#[test]
fn two_handles_on_one_object_are_the_same_after_a_move() {
    let heap: Heap<Value> = Heap::new(Config { nursery_bytes: 4096, stress: 1, ..Config::default() });
    let scope = heap.scope();
    let (a, b) = (scope.alloc(OBJECT, 1).unwrap(), scope.alloc(OBJECT, 1).unwrap());
    scope.store(a, 0, b);
    let again = scope.load(a, 0);
    scope.alloc(OBJECT, 1).unwrap();
    assert!(scope.is_same(b, again) && !scope.is_same(a, b));
}
