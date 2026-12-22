//! Objects on the heap: values by key, through collections. Run with `cargo test -p sg-object`.

use sg_heap::{Config, Heap, Local, Scope};
use sg_object::{
    Attributes, DefineError, Deleted, Objects, PropertyKey, ProtoId, Root, SlotIndex, KIND_OBJECT, KIND_STORE,
    MAX_CHANGES,
};
use sg_value::Value;

const PLAIN: Root = Root { proto: None, class: 0, inline_slots: 2, reserved: 0 };
const DATA: Attributes = Attributes::DATA;
const READ_ONLY: Attributes = Attributes::DATA.without(Attributes::WRITABLE);

/// A heap that collects every space before every allocation and poisons what it frees.
fn stressed() -> Heap<Value> {
    Heap::new(Config { nursery_bytes: 4096, stress: 1, ..Config::default() })
}

fn key(i: u32) -> PropertyKey {
    PropertyKey::string(i)
}

fn int(i: u32) -> Value {
    Value::int32(i as i32)
}

/// The number of a new object that is there to be a prototype.
fn prototype(objects: &Objects, scope: &Scope<Value>) -> ProtoId {
    let object = objects.create(scope, PLAIN).unwrap();
    objects.as_prototype(scope, object)
}

fn set(objects: &Objects, scope: &Scope<Value>, object: Local, k: u32, value: u32) {
    let value = scope.immediate(int(value));
    objects.define_own(scope, object, key(k), DATA, value).unwrap();
}

fn get(objects: &Objects, scope: &Scope<Value>, object: Local, k: u32) -> Option<Value> {
    let scope = scope.child();
    objects.get_own(&scope, object, key(k)).map(|(value, _)| scope.get(value))
}

#[test]
fn a_new_object_has_its_roots_shape_and_no_keys() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let proto = prototype(&objects, &scope);
    let root = Root { proto: Some(proto), class: 2, inline_slots: 2, reserved: 0 };
    let object = objects.create(&scope, root).unwrap();
    let shape = objects.shape(&scope, object);
    assert_eq!(scope.kind(object), KIND_OBJECT);
    assert_eq!(objects.shapes().proto(shape), Some(proto));
    assert_eq!((objects.shapes().class(shape), objects.shapes().property_count(shape)), (2, 0));
    assert_eq!(objects.own_keys(&scope, object), []);
    assert_eq!((get(&objects, &scope, object, 1), objects.overflow_len(&scope, object)), (None, 0));
    // Header, shape word, overflow, elements and two inline slots, for the object and for its prototype.
    assert_eq!(heap.used_bytes(), 2 * 48);
}

#[test]
fn values_come_back_by_key_through_every_collection() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    for k in 0..40 {
        set(&objects, &scope, object, k, k * 7);
        // A value that is an object of its own, kept alive by the property alone.
        let inner = scope.child();
        let other = objects.create(&inner, PLAIN).unwrap();
        set(&objects, &inner, other, 0, k);
        objects.define_own(&inner, object, key(1000 + k), DATA, other).unwrap();
    }
    heap.collect();
    for k in 0..40 {
        assert_eq!(get(&objects, &scope, object, k), Some(int(k * 7)));
        let inner = scope.child();
        let (other, _) = objects.get_own(&inner, object, key(1000 + k)).unwrap();
        assert_eq!(get(&objects, &inner, other, 0), Some(int(k)));
    }
    assert_eq!(get(&objects, &scope, object, 40), None);
    let keys: Vec<_> = objects.own_keys(&scope, object).into_iter().map(|(key, _)| key).collect();
    assert_eq!(keys, (0..40).flat_map(|k| [key(k), key(1000 + k)]).collect::<Vec<_>>());
}

#[test]
fn objects_built_the_same_way_share_a_shape_and_a_cached_slot() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let make = |values: [u32; 3]| {
        let object = objects.create(&scope, PLAIN).unwrap();
        for (k, value) in values.into_iter().enumerate() {
            set(&objects, &scope, object, k as u32, value);
        }
        object
    };
    let (a, b) = (make([1, 2, 3]), make([4, 5, 6]));
    assert_eq!(objects.shape(&scope, a), objects.shape(&scope, b));
    // What an inline cache keeps: the shape and the slot. The third key is the first in the overflow array.
    let shape = objects.shape(&scope, a);
    let slots = [0, 1, 2].map(|k| objects.shapes().lookup(shape, key(k)).unwrap().slot);
    assert_eq!(slots, [SlotIndex::inline(0), SlotIndex::inline(1), SlotIndex::overflow(0)]);
    for (object, values) in [(a, [1, 2, 3]), (b, [4, 5, 6])] {
        for (slot, value) in slots.into_iter().zip(values) {
            assert_eq!(scope.get(objects.load(&scope, object, slot)), int(value));
        }
    }
    let nine = scope.immediate(int(9));
    objects.store(&scope, b, slots[2], nine);
    objects.store(&scope, b, slots[0], nine);
    assert_eq!([0, 1, 2].map(|k| get(&objects, &scope, b, k)), [Some(int(9)), Some(int(5)), Some(int(9))]);
    assert_eq!([0, 1, 2].map(|k| get(&objects, &scope, a, k)), [Some(int(1)), Some(int(2)), Some(int(3))]);
}

#[test]
fn the_overflow_array_doubles_and_keeps_what_it_held() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    let mut lengths = Vec::new();
    for k in 0..19 {
        set(&objects, &scope, object, k, k);
        lengths.push(objects.overflow_len(&scope, object));
    }
    assert_eq!(lengths, [0, 0, 4, 4, 4, 4, 8, 8, 8, 8, 16, 16, 16, 16, 16, 16, 16, 16, 32]);
    (0..19).for_each(|k| assert_eq!(get(&objects, &scope, object, k), Some(int(k))));
    heap.collect();
    // The object (48), its last array (16 + 32 * 8): the three shorter arrays are garbage.
    assert_eq!(heap.used_bytes(), 48 + 272);
}

#[test]
fn defining_a_key_again_changes_its_value_and_attributes_in_place() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let (a, b) = (objects.create(&scope, PLAIN).unwrap(), objects.create(&scope, PLAIN).unwrap());
    for object in [a, b] {
        (0..4).for_each(|k| set(&objects, &scope, object, k, k));
    }
    let before = objects.shape(&scope, a);
    for k in [1, 3] {
        let value = scope.immediate(int(50 + k));
        let slot = objects.shapes().lookup(before, key(k)).unwrap().slot;
        let property = objects.define_own(&scope, a, key(k), READ_ONLY, value).unwrap();
        assert_eq!((property.slot, property.attributes), (slot, READ_ONLY));
    }
    assert_ne!(objects.shape(&scope, a), before);
    assert_eq!(objects.shape(&scope, b), before, "the other object did not change");
    let attributes: Vec<_> = objects.own_keys(&scope, a).into_iter().map(|(_, attributes)| attributes).collect();
    assert_eq!(attributes, [DATA, READ_ONLY, DATA, READ_ONLY]);
    assert_eq!((0..4).map(|k| get(&objects, &scope, a, k)).collect::<Vec<_>>(), [0, 51, 2, 53].map(|v| Some(int(v))));
    // The same value and attributes again: nothing moves.
    let shape = objects.shape(&scope, a);
    set(&objects, &scope, b, 0, 0);
    let value = scope.immediate(int(51));
    objects.define_own(&scope, a, key(1), READ_ONLY, value).unwrap();
    assert_eq!((objects.shape(&scope, a), objects.shape(&scope, b)), (shape, before));
}

#[test]
fn deleting_the_newest_key_steps_back_and_lets_go_of_the_value() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    let mut shapes = vec![objects.shape(&scope, object)];
    for k in 0..4 {
        let inner = scope.child();
        let value = objects.create(&inner, PLAIN).unwrap();
        objects.define_own(&inner, object, key(k), DATA, value).unwrap();
        shapes.push(objects.shape(&inner, object));
    }
    heap.collect();
    // Five objects and one overflow array of four.
    assert_eq!(heap.used_bytes(), 5 * 48 + 48);
    assert_eq!(objects.delete_own(&scope, object, key(9)), Deleted::Absent);
    for k in (0..4).rev() {
        assert_eq!(objects.delete_own(&scope, object, key(k)), Deleted::Removed);
        assert_eq!((objects.shape(&scope, object), get(&objects, &scope, object, k)), (shapes[k as usize], None));
        heap.collect();
        assert_eq!(heap.used_bytes(), (k as usize + 1) * 48 + 48, "the value of key {k} is garbage now");
    }
    // The array stays; a key added again uses it, and reads what was written and not what was there.
    assert_eq!(objects.overflow_len(&scope, object), 4);
    (0..4).for_each(|k| set(&objects, &scope, object, k, k));
    assert_eq!((objects.shape(&scope, object), objects.overflow_len(&scope, object)), (shapes[4], 4));
}

#[test]
fn an_array_longer_than_the_shape_needs_is_kept() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    (0..7).for_each(|k| set(&objects, &scope, object, k, k));
    assert_eq!(objects.overflow_len(&scope, object), 8);
    (3..7).rev().for_each(|k| assert_eq!(objects.delete_own(&scope, object, key(k)), Deleted::Removed));
    // One key is in the array now. A shape with up to four there asks for an array of four.
    let allocations = heap.counters().allocations;
    (3..7).for_each(|k| set(&objects, &scope, object, k, k + 10));
    assert_eq!((objects.overflow_len(&scope, object), heap.counters().allocations), (8, allocations));
    let values: Vec<_> = (0..7).map(|k| get(&objects, &scope, object, k)).collect();
    assert_eq!(values, [0, 1, 2, 13, 14, 15, 16].map(|v| Some(int(v))));
}

#[test]
fn the_other_half_of_the_shape_word_is_left_alone() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    // The elements kind will live in the high half.
    scope.set_meta(object, scope.meta(object) | 5 << 32);
    set(&objects, &scope, object, 0, 1);
    set(&objects, &scope, object, 1, 1);
    objects.delete_own(&scope, object, key(1));
    objects.prevent_extensions(&scope, object);
    assert!(objects.set_proto(&scope, object, Some(prototype(&objects, &scope))));
    objects.as_prototype(&scope, object);
    let shape = objects.shape(&scope, object);
    assert_eq!(scope.meta(object), 5 << 32 | u64::from(shape.to_bits()));
    assert_eq!(objects.shapes().property_count(shape), 1);
}

#[test]
fn only_an_object_with_a_shape_has_one() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    let array = scope.alloc(KIND_STORE, 1).unwrap();
    scope.set_meta(array, scope.meta(object));
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| objects.shape(&scope, array)));
    assert!(refused.is_err());
}

#[test]
fn an_object_that_takes_no_new_keys_still_takes_new_values() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let (object, other) = (objects.create(&scope, PLAIN).unwrap(), objects.create(&scope, PLAIN).unwrap());
    for object in [object, other] {
        set(&objects, &scope, object, 0, 1);
    }
    objects.prevent_extensions(&scope, object);
    let proto = prototype(&objects, &scope);
    assert!(objects.set_proto(&scope, object, Some(proto)));
    let shape = objects.shape(&scope, object);
    assert!(!objects.shapes().is_extensible(shape) && objects.shapes().proto(shape) == Some(proto));
    let two = scope.immediate(int(2));
    assert_eq!(objects.define_own(&scope, object, key(1), DATA, two), Err(DefineError::NotExtensible));
    assert_eq!((objects.shape(&scope, object), get(&objects, &scope, object, 1)), (shape, None));
    objects.define_own(&scope, object, key(0), DATA, two).unwrap();
    assert_eq!((get(&objects, &scope, object, 0), get(&objects, &scope, other, 0)), (Some(int(2)), Some(int(1))));
    let untouched = objects.shape(&scope, other);
    assert!(objects.shapes().is_extensible(untouched) && objects.shapes().proto(untouched).is_none());
}

#[test]
fn deleting_an_older_key_makes_the_object_a_dictionary() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let (object, other) = (objects.create(&scope, PLAIN).unwrap(), objects.create(&scope, PLAIN).unwrap());
    for object in [object, other] {
        (0..6).for_each(|k| set(&objects, &scope, object, k, k + 10));
    }
    let shared = objects.shape(&scope, other);
    assert_eq!(objects.delete_own(&scope, object, key(1)), Deleted::Removed);
    assert_eq!(objects.delete_own(&scope, object, key(3)), Deleted::Removed);
    let shape = objects.shape(&scope, object);
    assert!(objects.shapes().is_dictionary(shape) && !objects.shapes().is_dictionary(shared));
    assert_eq!(objects.shape(&scope, other), shared, "the other object is as it was");
    let values =
        |object| (0..7).map(|k| get(&objects, &scope, object, k).and_then(Value::as_int32)).collect::<Vec<_>>();
    assert_eq!(values(object), [Some(10), None, Some(12), None, Some(14), Some(15), None]);
    assert_eq!(values(other), [Some(10), Some(11), Some(12), Some(13), Some(14), Some(15), None]);
    // New keys go last in the order, into the slots that were freed: the array does not grow.
    let allocations = heap.counters().allocations;
    set(&objects, &scope, object, 6, 16);
    set(&objects, &scope, object, 1, 99);
    set(&objects, &scope, object, 4, 44);
    assert_eq!((objects.shape(&scope, object), heap.counters().allocations), (shape, allocations));
    let keys: Vec<_> = objects.own_keys(&scope, object).into_iter().map(|(key, _)| key).collect();
    assert_eq!(keys, [0, 2, 4, 5, 6, 1].map(key));
    assert_eq!(values(object), [Some(10), Some(99), Some(12), None, Some(44), Some(15), Some(16)]);
    assert_eq!(values(other), [Some(10), Some(11), Some(12), Some(13), Some(14), Some(15), None]);
    objects.prevent_extensions(&scope, object);
    let proto = prototype(&objects, &scope);
    assert!(objects.set_proto(&scope, object, Some(proto)));
    let three = scope.immediate(int(3));
    assert_eq!(objects.define_own(&scope, object, key(3), DATA, three), Err(DefineError::NotExtensible));
    objects.define_own(&scope, object, key(0), READ_ONLY, three).unwrap();
    assert_eq!(objects.own_keys(&scope, object)[0], (key(0), READ_ONLY));
    assert_eq!((objects.shape(&scope, object), objects.shapes().proto(shape)), (shape, Some(proto)));
    heap.collect();
    assert_eq!(values(object), [Some(3), Some(99), Some(12), None, Some(44), Some(15), Some(16)]);
}

#[test]
fn a_value_deleted_from_a_dictionary_is_garbage() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    for k in 0..4 {
        let inner = scope.child();
        let value = objects.create(&inner, PLAIN).unwrap();
        objects.define_own(&inner, object, key(k), DATA, value).unwrap();
    }
    for (k, left) in [(1, 3), (2, 2), (0, 1), (3, 0)] {
        assert_eq!(objects.delete_own(&scope, object, key(k)), Deleted::Removed);
        heap.collect();
        assert_eq!(heap.used_bytes(), (left + 1) * 48 + 48, "after key {k}");
    }
    assert_eq!(objects.own_keys(&scope, object), []);
}

#[test]
fn an_object_with_too_many_keys_for_a_shape_becomes_a_dictionary() {
    let heap = Heap::new(Config { nursery_bytes: 1 << 16, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    (0..sg_object::MAX_PROPERTIES).for_each(|k| set(&objects, &scope, object, k, k));
    assert!(!objects.shapes().is_dictionary(objects.shape(&scope, object)));
    (sg_object::MAX_PROPERTIES..3000).for_each(|k| set(&objects, &scope, object, k, k));
    assert!(objects.shapes().is_dictionary(objects.shape(&scope, object)));
    heap.collect();
    (0..3000).for_each(|k| assert_eq!(get(&objects, &scope, object, k), Some(int(k))));
    assert_eq!((objects.own_keys(&scope, object).len(), objects.overflow_len(&scope, object)), (3000, 4096));
}

#[test]
fn running_out_of_memory_while_a_dictionary_grows_leaves_it_whole() {
    let heap = Heap::new(Config { nursery_bytes: 4096, max_old_bytes: 600 << 10, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    let value = scope.immediate(int(1));
    let mut k = 0;
    let error = loop {
        match objects.define_own(&scope, object, key(k), DATA, value) {
            Ok(_) => k += 1,
            Err(error) => break error,
        }
        assert!(k < 1 << 20, "nothing stopped it");
    };
    assert_eq!(error, DefineError::OutOfMemory);
    let shape = objects.shape(&scope, object);
    assert!(objects.shapes().is_dictionary(shape) && objects.shapes().property_count(shape) == k);
    assert_eq!((get(&objects, &scope, object, k), get(&objects, &scope, object, k - 1)), (None, Some(int(1))));
    assert_eq!(objects.own_keys(&scope, object).last(), Some(&(key(k - 1), DATA)));
    // It is still an object that works: a key can go and another can come in its place.
    assert_eq!(objects.delete_own(&scope, object, key(0)), Deleted::Removed);
    set(&objects, &scope, object, k, 2);
    assert_eq!((get(&objects, &scope, object, k), get(&objects, &scope, object, 0)), (Some(int(2)), None));
}

#[test]
fn running_out_of_memory_while_growing_leaves_the_object_whole() {
    // Room for the objects and a few arrays, not for all of them: arrays above 64 KB are mapped one by one.
    let heap = Heap::new(Config { nursery_bytes: 4096, max_old_bytes: 600 << 10, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let mut made = Vec::new();
    let failed = 'outer: loop {
        let object = objects.create(&scope, PLAIN).unwrap();
        made.push(object);
        for k in 0..sg_object::MAX_PROPERTIES {
            let value = scope.immediate(int(k));
            match objects.define_own(&scope, object, key(k), DATA, value) {
                Ok(_) => {}
                Err(error) => break 'outer (error, k),
            }
        }
        assert!(made.len() < 1000, "nothing stopped it");
    };
    assert_eq!(failed.0, DefineError::OutOfMemory);
    let last = *made.last().unwrap();
    let shape = objects.shape(&scope, last);
    assert_eq!(objects.shapes().property_count(shape), failed.1);
    assert_eq!(get(&objects, &scope, last, failed.1), None);
    for &object in &made[..made.len() - 1] {
        assert_eq!(get(&objects, &scope, object, 1023), Some(int(1023)));
    }
    (0..failed.1).for_each(|k| assert_eq!(get(&objects, &scope, last, k), Some(int(k))));
}

#[test]
fn a_sweep_frees_the_shapes_of_dead_objects_only() {
    let heap = Heap::new(Config { nursery_bytes: 4096, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let kept = objects.create(&scope, PLAIN).unwrap();
    (0..3).for_each(|k| set(&objects, &scope, kept, k, k));
    let big = objects.create(&scope, Root { inline_slots: 200, ..PLAIN }).unwrap();
    let old = {
        let inner = scope.child();
        let dead = objects.create(&inner, PLAIN).unwrap();
        (10..15).for_each(|k| set(&objects, &inner, dead, k, k));
        // Promote all three, then forget one.
        heap.scavenge();
        heap.scavenge();
        objects.shape(&inner, dead)
    };
    let young = objects.create(&scope, Root { class: 7, ..PLAIN }).unwrap();
    // Something that is not an object with a shape, whose second word happens to look like the dead shape's id.
    let array = scope.alloc(KIND_STORE, 1).unwrap();
    scope.set_meta(array, u64::from(old.to_bits()));
    let live = [kept, big, young].map(|object| objects.shape(&scope, object));
    let before = objects.shapes().len();
    assert_eq!(objects.sweep_shapes(&heap), [], "dead but not collected: its shape stays");
    heap.collect();
    let freed = objects.sweep_shapes(&heap);
    assert_eq!(freed.len(), 5, "{freed:?}");
    assert!(freed.contains(&old) && live.iter().all(|shape| !freed.contains(shape)));
    assert_eq!(objects.shapes().len(), before - 5);
    assert_eq!([kept, big, young].map(|object| objects.shape(&scope, object)), live);
    assert_eq!((0..3).map(|k| get(&objects, &scope, kept, k)).collect::<Vec<_>>(), [0, 1, 2].map(|k| Some(int(k))));
    // A freed id is used again, and means the new shape.
    let again = objects.create(&scope, PLAIN).unwrap();
    set(&objects, &scope, again, 77, 1);
    assert!(freed.contains(&objects.shape(&scope, again)));
    assert_eq!(get(&objects, &scope, again, 77), Some(int(1)));
}

/// Random definitions, writes, deletions and collections on a few objects, against a plain model.
#[test]
fn objects_match_a_model_through_random_work() {
    let heap = Heap::new(Config { nursery_bytes: 4096, stress: 13, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = |below: u32| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 33) as u32 % below
    };
    let made: Vec<Local> =
        (0..6).map(|i| objects.create(&scope, Root { inline_slots: i, ..PLAIN }).unwrap()).collect();
    let mut model: Vec<Vec<(u32, u32, Attributes)>> = vec![Vec::new(); 6];
    // How each object's shape was made: whether the step added the key, the key, its attributes.
    let mut steps: Vec<Vec<(bool, u32, Attributes)>> = vec![Vec::new(); 6];
    let mut dictionary = [false; 6];
    let rounds = if cfg!(miri) { 300 } else { 20_000 };
    for round in 0..rounds {
        let which = random(6) as usize;
        let (object, entries) = (made[which], &mut model[which]);
        let k = random(24);
        let place = entries.iter().position(|entry| entry.0 == k);
        match random(10) {
            0..=5 => {
                let (value, attributes) = (random(1000), if random(4) == 0 { READ_ONLY } else { DATA });
                let inner = scope.child();
                let handle = inner.immediate(int(value));
                objects.define_own(&inner, object, key(k), attributes, handle).unwrap();
                match place {
                    Some(place) => {
                        if entries[place].2 != attributes {
                            steps[which].push((false, k, attributes));
                        }
                        entries[place] = (k, value, attributes);
                    }
                    None => {
                        steps[which].push((true, k, attributes));
                        entries.push((k, value, attributes));
                    }
                }
            }
            6..=8 => {
                // Deleting anything but the key the last step added makes a dictionary, for good.
                let newest = steps[which].last().is_some_and(|step| step.0 && step.1 == k);
                let expected = if place.is_some() { Deleted::Removed } else { Deleted::Absent };
                assert_eq!(objects.delete_own(&scope, object, key(k)), expected, "round {round}");
                if let Some(place) = place {
                    entries.remove(place);
                    steps[which].pop();
                    dictionary[which] |= !newest;
                }
            }
            _ if round % 50 == 0 => {
                heap.collect();
                objects.sweep_shapes(&heap);
            }
            _ => {}
        }
        let inner = scope.child();
        let shape = objects.shape(&inner, object);
        assert_eq!(objects.shapes().is_dictionary(shape), dictionary[which], "round {round}");
        let keys: Vec<_> = objects.own_keys(&inner, object);
        assert_eq!(keys, entries.iter().map(|&(k, _, a)| (key(k), a)).collect::<Vec<_>>(), "round {round}");
        for &(k, value, _) in entries.iter() {
            assert_eq!(get(&objects, &inner, object, k), Some(int(value)), "round {round} key {k}");
        }
    }
    assert_eq!(dictionary, [true; 6]);
}

#[test]
fn a_sweep_frees_a_dead_objects_dictionary() {
    let heap = Heap::new(Config { nursery_bytes: 4096, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    fn make<'s>(objects: &Objects, scope: &'s Scope<Value>) -> Local<'s> {
        let object = objects.create(scope, PLAIN).unwrap();
        (0..3).for_each(|k| set(objects, scope, object, k, k));
        objects.delete_own(scope, object, key(0));
        object
    }
    let (kept, plain) = (make(&objects, &scope), objects.create(&scope, PLAIN).unwrap());
    let dead = {
        let inner = scope.child();
        let dead = make(&objects, &inner);
        objects.shape(&inner, dead)
    };
    heap.collect();
    // The dead dictionary, and the three shapes both objects grew through: no object has those now.
    let freed = objects.sweep_shapes(&heap);
    assert!(freed.len() == 4 && freed.contains(&dead), "{freed:?}");
    assert_eq!((get(&objects, &scope, kept, 1), get(&objects, &scope, kept, 0)), (Some(int(1)), None));
    // The dead dictionary had the same description as the root; the root is still the root.
    let again = objects.create(&scope, PLAIN).unwrap();
    assert_eq!(objects.shape(&scope, again), objects.shape(&scope, plain));
    set(&objects, &scope, again, 5, 5);
    assert_eq!(get(&objects, &scope, kept, 5), None);
}

/// The bound on steps that are not additions, seen from an object: it gets a dictionary of its own, keeps every
/// value, and the objects it shared a shape with are not touched.
#[test]
fn an_object_that_keeps_changing_gets_a_dictionary_and_the_others_keep_their_shape() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let make = || {
        let object = objects.create(&scope, PLAIN).unwrap();
        (1..=6).for_each(|k| set(&objects, &scope, object, k, k));
        object
    };
    let (busy, still) = (make(), make());
    let shared = objects.shape(&scope, still);
    assert_eq!(objects.shape(&scope, busy), shared);
    let protos = [prototype(&objects, &scope), prototype(&objects, &scope)];
    let before = objects.shapes().len();
    for turn in 0..200 {
        let inner = scope.child();
        let attributes = [READ_ONLY, DATA][turn as usize % 2];
        objects.define_own(&inner, busy, key(3), attributes, inner.immediate(int(turn))).unwrap();
        assert!(objects.set_proto(&inner, busy, Some(protos[turn as usize % 2])));
    }
    let own = objects.shape(&scope, busy);
    assert!(objects.shapes().is_dictionary(own));
    assert!(objects.shapes().len() <= before + MAX_CHANGES as usize + 1, "{} from {before}", objects.shapes().len());
    assert_eq!(objects.shapes().proto(own), Some(protos[1]));
    assert_eq!(objects.shapes().lookup(own, key(3)).unwrap().attributes, DATA);
    let values = |object| [1, 2, 3, 4, 5, 6].map(|k| get(&objects, &scope, object, k).unwrap());
    assert_eq!(values(busy), [1, 2, 199, 4, 5, 6].map(int));
    assert_eq!((objects.shape(&scope, still), values(still)), (shared, [1, 2, 3, 4, 5, 6].map(int)));
    assert_eq!(objects.shapes().proto(shared), None);
    // It goes on as any dictionary does.
    set(&objects, &scope, busy, 7, 7);
    assert_eq!(objects.delete_own(&scope, busy, key(1)), Deleted::Removed);
    objects.prevent_extensions(&scope, busy);
    assert_eq!(objects.shape(&scope, busy), own);
    assert_eq!((get(&objects, &scope, busy, 7), get(&objects, &scope, busy, 1)), (Some(int(7)), None));
    // After a collection the dictionary is still the object's and the steps on the way to it are gone.
    objects.collect(&scope);
    assert_eq!(objects.shapes().len(), before + 1);
    assert_eq!((values(still), get(&objects, &scope, busy, 3)), ([1, 2, 3, 4, 5, 6].map(int), Some(int(199))));
}

#[test]
#[should_panic(expected = "accessor is not writable")]
fn an_element_cannot_be_a_writable_accessor() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    let both = Attributes::ACCESSOR.with(Attributes::WRITABLE);
    _ = objects.define_index(&scope, object, 0, both, scope.immediate(int(1)));
}
