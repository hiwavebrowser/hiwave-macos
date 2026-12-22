//! Elements: values by array index, and what the object says about them. Run with `cargo test -p sg-object`.

use sg_heap::{Config, Heap, Local, Scope};
use sg_object::ElementsKind::{self, *};
use sg_object::{Attributes, DefineError, Deleted, Found, Objects, PropertyKey, Root, MAX_GAP};
use sg_value::{Kind, Value};
use std::collections::BTreeMap;

const PLAIN: Root = Root { proto: None, class: 0, inline_slots: 2, reserved: 0 };
const DATA: Attributes = Attributes::DATA;
const READ_ONLY: Attributes = Attributes::DATA.without(Attributes::WRITABLE);
const UNDEFINED: Value = Value::undefined();

/// A heap that collects every space before every allocation and poisons what it frees.
fn stressed() -> Heap<Value> {
    Heap::new(Config { nursery_bytes: 4096, stress: 1, ..Config::default() })
}

fn int(i: u32) -> Value {
    Value::int32(i as i32)
}

fn at(objects: &Objects, scope: &Scope<Value>, object: Local, index: u32) -> Option<Value> {
    let scope = scope.child();
    match objects.get_index(&scope, object, index) {
        Found::Data(value) => Some(scope.get(value)),
        Found::Accessor(_) => panic!("element {index} is an accessor"),
        Found::Absent => None,
    }
}

/// `object[index] = value` for a value that is not on the heap; whether the short way did it.
fn put(objects: &Objects, scope: &Scope<Value>, object: Local, index: u32, value: Value) -> bool {
    objects.set_index(scope, object, index, scope.immediate(value)).unwrap()
}

fn define(objects: &Objects, scope: &Scope<Value>, object: Local, index: u32, attributes: Attributes, value: Value) {
    objects.define_index(scope, object, index, attributes, scope.immediate(value)).unwrap();
}

fn indices(objects: &Objects, scope: &Scope<Value>, object: Local) -> Vec<u32> {
    objects.own_indices(scope, object).into_iter().map(|(index, _)| index).collect()
}

fn state(objects: &Objects, scope: &Scope<Value>, object: Local) -> (ElementsKind, u32) {
    (objects.elements_kind(scope, object), objects.elements_len(scope, object))
}

#[test]
fn a_new_object_has_no_elements_and_no_array_for_them() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    assert_eq!(state(&objects, &scope, object), (PackedInt, 0));
    assert_eq!((at(&objects, &scope, object, 0), objects.elements_capacity(&scope, object)), (None, 0));
    assert_eq!(objects.own_indices(&scope, object), []);
    assert_eq!(objects.delete_index(&scope, object, 0), Deleted::Absent);
    assert_eq!(heap.used_bytes(), 48);
}

#[test]
fn elements_come_back_by_index_through_every_collection() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    let shape = objects.shape(&scope, object);
    for i in 0..300 {
        // Every third element is an object that nothing else holds.
        let inner = scope.child();
        let value = match i % 3 {
            0 => {
                let element = objects.create(&inner, PLAIN).unwrap();
                objects.define_own(&inner, element, PropertyKey::string(1), DATA, inner.immediate(int(i))).unwrap();
                element
            }
            _ => inner.immediate(int(i)),
        };
        assert!(objects.set_index(&inner, object, i, value).unwrap());
    }
    assert_eq!(state(&objects, &scope, object), (Packed, 300));
    assert_eq!(objects.shape(&scope, object), shape, "elements are not in the shape");
    for i in 0..300 {
        let inner = scope.child();
        let Found::Data(value) = objects.get_index(&inner, object, i) else { panic!("element {i} is gone") };
        let value = match i % 3 {
            0 => objects.get_own(&inner, value, PropertyKey::string(1)).unwrap().0,
            _ => value,
        };
        assert_eq!(inner.get(value), int(i));
    }
    assert_eq!(indices(&objects, &scope, object), (0..300).collect::<Vec<_>>());
    assert_eq!(at(&objects, &scope, object, 300), None);
}

#[test]
fn the_kind_follows_what_was_stored_and_never_goes_back() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let string = scope.alloc(sg_heap::STRING, 1).unwrap();
    assert_eq!(scope.get(string).kind(), Kind::String);
    // What is stored at the end of the array, one after another, and the kind after each.
    let steps: [(&[Value], [ElementsKind; 6]); 2] = [
        (
            &[int(1), int(2), Value::number(1.5), int(3), UNDEFINED, int(4)],
            [PackedInt, PackedInt, PackedDouble, PackedDouble, Packed, Packed],
        ),
        (
            &[Value::number(-0.0), Value::number(f64::NAN), Value::bool(true), Value::null(), int(1), int(2)],
            [PackedDouble, PackedDouble, Packed, Packed, Packed, Packed],
        ),
    ];
    for (values, kinds) in steps {
        for skip in [0, 1] {
            let object = objects.create(&scope, PLAIN).unwrap();
            // With `skip`, an index is left out first, and every kind is the one with holes.
            let first = 2 * skip;
            assert!(put(&objects, &scope, object, first, int(0)));
            for (i, (&value, kind)) in values.iter().zip(kinds).enumerate() {
                let index = first + 1 + i as u32;
                assert!(put(&objects, &scope, object, index, value));
                let kind = ElementsKind::from_bits(kind as u8 + skip as u8).unwrap();
                assert_eq!(state(&objects, &scope, object), (kind, index + 1), "after {value:?}");
                assert_eq!(kind.is_holey(), skip == 1);
            }
            // Writing over what is there is judged the same way.
            assert!(objects.set_index(&scope, object, first, string).unwrap());
            let kind = ElementsKind::from_bits(Packed as u8 + skip as u8).unwrap();
            assert_eq!(objects.elements_kind(&scope, object), kind);
            let inner = scope.child();
            let Found::Data(read) = objects.get_index(&inner, object, first) else { panic!("gone") };
            assert!(inner.is_same(read, string));
        }
    }
    assert_eq!(ElementsKind::from_bits(6), Some(Dictionary));
    assert!(ElementsKind::from_bits(7).is_none() && Dictionary.is_holey());
}

#[test]
fn a_hole_is_absent_which_undefined_is_not() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    assert!(put(&objects, &scope, object, 0, int(7)) && put(&objects, &scope, object, 3, int(8)));
    assert_eq!(state(&objects, &scope, object), (HoleyInt, 4));
    let read = |index| at(&objects, &scope, object, index);
    assert_eq!([read(0), read(1), read(2), read(3), read(4)], [Some(int(7)), None, None, Some(int(8)), None]);
    assert!(objects.get_own_index(&scope, object, 1).is_none());
    assert!(put(&objects, &scope, object, 1, UNDEFINED));
    assert_eq!((read(1), read(2)), (Some(UNDEFINED), None));
    assert_eq!(objects.own_indices(&scope, object), [(0, DATA), (1, DATA), (3, DATA)]);
    assert_eq!(state(&objects, &scope, object), (Holey, 4));
    // Filling the last hole does not make it packed again.
    assert!(put(&objects, &scope, object, 2, int(9)));
    assert_eq!(state(&objects, &scope, object), (Holey, 4));
}

#[test]
fn deleting_an_element_leaves_a_hole_and_lets_go_of_the_value() {
    let heap = Heap::new(Config { nursery_bytes: 4096, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    for i in 0..4 {
        let inner = scope.child();
        assert!(objects.set_index(&inner, object, i, objects.create(&inner, PLAIN).unwrap()).unwrap());
    }
    heap.collect();
    let before = heap.used_bytes();
    assert_eq!(objects.delete_index(&scope, object, 1), Deleted::Removed);
    assert_eq!(objects.delete_index(&scope, object, 1), Deleted::Absent);
    assert_eq!(objects.delete_index(&scope, object, 4), Deleted::Absent);
    assert_eq!(objects.delete_index(&scope, object, u32::MAX - 1), Deleted::Absent);
    assert_eq!((state(&objects, &scope, object), indices(&objects, &scope, object)), ((Holey, 4), vec![0, 2, 3]));
    // The last one too: the length stays, the element is gone.
    assert_eq!(objects.delete_index(&scope, object, 3), Deleted::Removed);
    assert_eq!((state(&objects, &scope, object), indices(&objects, &scope, object)), ((Holey, 4), vec![0, 2]));
    heap.collect();
    assert_eq!(before - heap.used_bytes(), 2 * 48, "the two objects that were elements are freed");
    // The same from a dictionary, where a delete moves the later ones down.
    define(&objects, &scope, object, 1, READ_ONLY, int(1));
    for i in [3, 4] {
        let inner = scope.child();
        objects.define_index(&inner, object, i, DATA, objects.create(&inner, PLAIN).unwrap()).unwrap();
    }
    heap.collect();
    let before = heap.used_bytes();
    assert_eq!(objects.delete_index(&scope, object, 0), Deleted::Removed);
    assert_eq!(objects.delete_index(&scope, object, 4), Deleted::Removed);
    assert_eq!((state(&objects, &scope, object), indices(&objects, &scope, object)), ((Dictionary, 4), vec![1, 2, 3]));
    heap.collect();
    assert_eq!(before - heap.used_bytes(), 2 * 48);
}

#[test]
fn appending_grows_the_array_by_half_and_reserving_by_what_was_asked() {
    let heap = Heap::new(Config { nursery_bytes: 4096, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    let (mut capacities, mut last) = (0, 0);
    for i in 0..10_000 {
        assert!(put(&objects, &scope, object, i, int(i)));
        let capacity = objects.elements_capacity(&scope, object);
        let needed = i + 1;
        assert!(capacity >= needed && capacity <= needed + needed / 2 + 16, "{capacity} slots for {i}");
        capacities += u32::from(capacity != last);
        last = capacity;
    }
    assert!(capacities < 20, "the array was replaced {capacities} times");
    assert_eq!(state(&objects, &scope, object), (PackedInt, 10_000));
    // A literal asks for what it needs and gets exactly that.
    let literal = objects.create(&scope, PLAIN).unwrap();
    objects.reserve_elements(&scope, literal, 3).unwrap();
    assert_eq!((objects.elements_capacity(&scope, literal), state(&objects, &scope, literal)), (3, (PackedInt, 0)));
    (0..3).for_each(|i| assert!(put(&objects, &scope, literal, i, int(i))));
    objects.reserve_elements(&scope, literal, 2).unwrap();
    assert_eq!((objects.elements_capacity(&scope, literal), state(&objects, &scope, literal)), (3, (PackedInt, 3)));
    objects.reserve_elements(&scope, literal, 40).unwrap();
    assert_eq!((objects.elements_capacity(&scope, literal), at(&objects, &scope, literal, 2)), (40, Some(int(2))));
}

#[test]
fn a_store_far_past_the_end_makes_a_dictionary_not_a_long_array() {
    let heap = Heap::new(Config { nursery_bytes: 4096, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    (0..5).for_each(|i| assert!(put(&objects, &scope, object, i, int(i))));
    let capacity = objects.elements_capacity(&scope, object);
    {
        // The last index that still grows the array, on another object.
        let inner = scope.child();
        let near = objects.create(&inner, PLAIN).unwrap();
        (0..5).for_each(|i| assert!(put(&objects, &inner, near, i, int(i))));
        assert!(put(&objects, &inner, near, capacity + MAX_GAP - 1, int(1)));
        assert_eq!(state(&objects, &inner, near), (HoleyInt, capacity + MAX_GAP));
    }
    // One further, and the short way says no and changes nothing.
    assert!(!put(&objects, &scope, object, capacity + MAX_GAP, int(1)));
    assert_eq!(state(&objects, &scope, object), (PackedInt, 5));
    assert_eq!(objects.elements_capacity(&scope, object), capacity);
    let far = u32::MAX - 1;
    define(&objects, &scope, object, far, DATA, int(99));
    assert_eq!(state(&objects, &scope, object), (Dictionary, u32::MAX));
    define(&objects, &scope, object, 1 << 20, DATA, Value::number(0.5));
    assert_eq!(indices(&objects, &scope, object), [0, 1, 2, 3, 4, 1 << 20, far]);
    let read = |index| at(&objects, &scope, object, index);
    let half = Some(Value::number(0.5));
    assert_eq!([read(4), read(5), read(1 << 20), read(far)], [Some(int(4)), None, half, Some(int(99))]);
    heap.collect();
    assert!(heap.used_bytes() < 1024, "{} bytes for seven elements", heap.used_bytes());
    // A dictionary is always done the long way, and stays one.
    assert!(!put(&objects, &scope, object, 0, int(1)) && !put(&objects, &scope, object, 5, int(1)));
    assert_eq!((read(0), read(5)), (Some(int(0)), None));
    define(&objects, &scope, object, 5, DATA, int(5));
    assert_eq!((read(5), state(&objects, &scope, object)), (Some(int(5)), (Dictionary, u32::MAX)));
}

#[test]
fn an_element_that_is_not_plain_data_makes_a_dictionary_that_keeps_its_attributes() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    (0..3).for_each(|i| assert!(put(&objects, &scope, object, i, int(i))));
    define(&objects, &scope, object, 1, READ_ONLY, int(10));
    assert_eq!(state(&objects, &scope, object), (Dictionary, 3));
    assert_eq!(objects.own_indices(&scope, object), [(0, DATA), (1, READ_ONLY), (2, DATA)]);
    // It was made with room for more, and asking for room does nothing to it.
    assert_eq!(objects.elements_capacity(&scope, object), 8);
    objects.reserve_elements(&scope, object, 100).unwrap();
    assert_eq!((objects.elements_capacity(&scope, object), indices(&objects, &scope, object)), (8, vec![0, 1, 2]));
    let own = |index| {
        let inner = scope.child();
        objects.get_own_index(&inner, object, index).map(|(value, attributes)| (inner.get(value), attributes))
    };
    assert_eq!([own(0), own(1), own(3)], [Some((int(0), DATA)), Some((int(10), READ_ONLY)), None]);
    // Indices arrive in any order and are kept in theirs.
    for index in [70, 9, 4_000_000, 33, 5, 800] {
        define(&objects, &scope, object, index, DATA, int(index));
    }
    assert_eq!(indices(&objects, &scope, object), [0, 1, 2, 5, 9, 33, 70, 800, 4_000_000]);
    assert_eq!((own(33), own(34)), (Some((int(33), DATA)), None));
    // A define replaces value and attributes; a delete closes the gap.
    define(&objects, &scope, object, 1, DATA, int(11));
    assert_eq!(objects.delete_index(&scope, object, 9), Deleted::Removed);
    assert_eq!(objects.delete_index(&scope, object, 9), Deleted::Absent);
    assert_eq!((own(1), own(9), own(33)), (Some((int(11), DATA)), None, Some((int(33), DATA))));
    assert_eq!(indices(&objects, &scope, object), [0, 1, 2, 5, 33, 70, 800, 4_000_000]);
    assert_eq!(state(&objects, &scope, object), (Dictionary, 4_000_001));
    // An accessor is told apart from data.
    let pair = objects.create(&scope, PLAIN).unwrap();
    objects.define_index(&scope, object, 6, Attributes::ACCESSOR, pair).unwrap();
    let Found::Accessor(found) = objects.get_index(&scope, object, 6) else { panic!("not an accessor") };
    assert!(scope.is_same(found, pair));
}

#[test]
fn an_object_that_takes_no_new_keys_takes_no_new_elements() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let value = scope.immediate(int(5));
    for dictionary in [false, true] {
        let object = objects.create(&scope, PLAIN).unwrap();
        assert!(put(&objects, &scope, object, 0, int(0)) && put(&objects, &scope, object, 2, int(2)));
        if dictionary {
            define(&objects, &scope, object, 2, READ_ONLY, int(2));
        }
        objects.prevent_extensions(&scope, object);
        // Not a hole, not the end, not far away; by the short way or the long.
        for index in [1, 3, 1 << 20] {
            assert!(!put(&objects, &scope, object, index, int(1)));
            assert_eq!(objects.define_index(&scope, object, index, DATA, value), Err(DefineError::NotExtensible));
        }
        assert_eq!(indices(&objects, &scope, object), [0, 2]);
        assert_eq!(objects.elements_len(&scope, object), 3);
        // What it has can still be written.
        assert_eq!(put(&objects, &scope, object, 0, int(9)), !dictionary);
        define(&objects, &scope, object, 0, DATA, int(9));
        assert_eq!(at(&objects, &scope, object, 0), Some(int(9)));
    }
}

#[test]
fn elements_and_keys_do_not_disturb_each_other() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let object = objects.create(&scope, PLAIN).unwrap();
    assert!(put(&objects, &scope, object, 0, Value::number(0.5)) && put(&objects, &scope, object, 2, int(2)));
    // Enough keys for the overflow array, then a dictionary of keys, then a prototype change.
    for k in 0..40 {
        objects.define_own(&scope, object, PropertyKey::string(k), DATA, scope.immediate(int(k))).unwrap();
    }
    assert_eq!(objects.delete_own(&scope, object, PropertyKey::string(3)), Deleted::Removed);
    let proto = objects.create(&scope, PLAIN).unwrap();
    assert!(objects.set_proto(&scope, object, Some(objects.as_prototype(&scope, proto))));
    assert_eq!(state(&objects, &scope, object), (HoleyDouble, 3));
    let read = |index| at(&objects, &scope, object, index);
    assert_eq!((read(0), read(2)), (Some(Value::number(0.5)), Some(int(2))));
    assert!(put(&objects, &scope, object, 1, UNDEFINED));
    assert_eq!(state(&objects, &scope, object), (Holey, 3));
    let shape = objects.shape(&scope, object);
    assert!(objects.shapes().is_dictionary(shape) && objects.shapes().property_count(shape) == 39);
    assert_eq!(objects.get_own(&scope, object, PropertyKey::string(39)).map(|(v, _)| scope.get(v)), Some(int(39)));
    // A collection that frees shapes still knows this object's.
    objects.collect(&scope);
    assert_eq!((objects.shape(&scope, object), state(&objects, &scope, object)), (shape, (Holey, 3)));
}

#[test]
fn when_memory_runs_out_the_elements_are_as_they_were() {
    let heap = Heap::new(Config { nursery_bytes: 4096, max_old_bytes: 600 << 10, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    for dictionary in [false, true] {
        let object = objects.create(&scope, PLAIN).unwrap();
        let value = scope.immediate(int(1));
        let mut i = 0;
        // Every 2,000th index of a dictionary; every index of an array.
        let index = |i: u32| if dictionary { i * 2_000 } else { i };
        loop {
            match objects.define_index(&scope, object, index(i), DATA, value) {
                Ok(()) => i += 1,
                Err(error) => break assert_eq!(error, DefineError::OutOfMemory),
            }
            assert!(i < 1 << 20, "nothing stopped it");
        }
        assert!(i > 1_000, "only {i} elements fitted");
        let kind = if dictionary { Dictionary } else { PackedInt };
        assert_eq!(state(&objects, &scope, object), (kind, index(i - 1) + 1));
        assert_eq!(objects.own_indices(&scope, object).len(), i as usize);
        let read = |index| at(&objects, &scope, object, index);
        assert_eq!((read(index(i - 1)), read(index(i))), (Some(int(1)), None));
        if !dictionary {
            assert_eq!(objects.set_index(&scope, object, i, value), Err(sg_heap::OutOfMemory));
            assert!(objects.reserve_elements(&scope, object, 1 << 30).is_err());
            assert_eq!(state(&objects, &scope, object), (kind, i));
        }
        // It still works: one goes, and what is there can be written.
        assert_eq!(objects.delete_index(&scope, object, index(0)), Deleted::Removed);
        define(&objects, &scope, object, index(1), DATA, int(2));
        assert_eq!((read(index(0)), read(index(1))), (None, Some(int(2))));
    }
}

/// What the model says an element is: a value that is not on the heap, or an object that has this number.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Expect {
    Plain(Value),
    Object(u32),
}

struct Random(u64);

impl Random {
    fn next(&mut self, below: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 20) % u64::from(below)) as u32
    }
}

/// What the test knows of one object: its elements, whether it takes new ones, and its kind and length last time.
struct Model {
    elements: BTreeMap<u32, (Expect, Attributes)>,
    extensible: bool,
    kind: ElementsKind,
    len: u32,
}

/// Four objects whose elements are stored, redefined and deleted at random, against a map. Each object stores a
/// narrower or a wider mix of values, and every other set of four leaves no index out and deletes nothing, so
/// that every kind is reached and lived in.
#[test]
fn elements_agree_with_a_map_through_random_changes() {
    let stress = if cfg!(miri) { 1 } else { 7 };
    let heap = Heap::new(Config { nursery_bytes: 4096, stress, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let rounds = if cfg!(miri) { 300 } else { 30_000 };
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let slots: Vec<Local> = (0..4).map(|_| scope.immediate(UNDEFINED)).collect();
    let mut models: Vec<Model> = Vec::new();
    let mut seen = std::collections::HashMap::new();
    let (mut short, mut long, mut refused) = (0, 0, 0);
    for round in 0..rounds {
        let which = random.next(4) as usize;
        // New objects now and then: a kind never goes back, so an old object has little left to show.
        if round % 400 == 0 {
            let inner = scope.child();
            models.clear();
            for &slot in &slots {
                scope.assign(slot, objects.create(&inner, PLAIN).unwrap());
                models.push(Model { elements: BTreeMap::new(), extensible: true, kind: PackedInt, len: 0 });
            }
        }
        let object = slots[which];
        let model = &mut models[which];
        let inner = scope.child();
        let len = objects.elements_len(&inner, object);
        let packed = (round / 400) % 2 == 0;
        let index = match random.next(100) {
            0..=69 if packed => len,
            _ if packed => random.next(len + 1),
            0..=59 => len.saturating_sub(2) + random.next(4),
            60..=84 => random.next(len + 1),
            85..=96 => len + random.next(300),
            97 if which == 3 => len + 2_000 + random.next(1 << 20),
            _ => random.next(len + 1),
        };
        let is_new = !model.elements.contains_key(&index);
        match random.next(100) {
            0..=69 => {
                let (value, expect) = match (which, random.next(10)) {
                    (0, _) | (_, 0..=4) => (inner.immediate(int(round)), Expect::Plain(int(round))),
                    (1, _) | (_, 5..=6) => {
                        let double = Value::number(f64::from(round) + 0.5);
                        (inner.immediate(double), Expect::Plain(double))
                    }
                    (_, 7) => (inner.immediate(UNDEFINED), Expect::Plain(UNDEFINED)),
                    _ => {
                        let element = objects.create(&inner, PLAIN).unwrap();
                        let number = inner.immediate(int(round));
                        objects.define_own(&inner, element, PropertyKey::string(1), DATA, number).unwrap();
                        (element, Expect::Object(round))
                    }
                };
                let capacity = objects.elements_capacity(&inner, object);
                if objects.set_index(&inner, object, index, value).unwrap() {
                    assert!(model.extensible || !is_new, "a new element on an object that takes none");
                    model.elements.insert(index, (expect, DATA));
                    short += 1;
                } else {
                    let closed = is_new && !model.extensible;
                    let why = model.kind == Dictionary || index >= capacity + MAX_GAP || closed;
                    assert!(why, "the short way refused index {index} for no reason");
                    match objects.define_index(&inner, object, index, DATA, value) {
                        Ok(()) => drop(model.elements.insert(index, (expect, DATA))),
                        Err(error) => assert!(error == DefineError::NotExtensible && closed),
                    }
                    long += u32::from(!closed);
                    refused += u32::from(closed);
                }
            }
            70..=74 if which >= 2 => {
                let choices = [READ_ONLY, Attributes::ENUMERABLE, Attributes::DATA.without(Attributes::CONFIGURABLE)];
                let attributes = choices[random.next(3) as usize];
                match objects.define_index(&inner, object, index, attributes, inner.immediate(int(round))) {
                    Ok(()) => drop(model.elements.insert(index, (Expect::Plain(int(round)), attributes))),
                    Err(error) => assert!(error == DefineError::NotExtensible && is_new && !model.extensible),
                }
            }
            75..=76 => {
                objects.prevent_extensions(&inner, object);
                model.extensible = false;
            }
            _ if packed => {}
            _ => {
                let expected = if model.elements.remove(&index).is_some() { Deleted::Removed } else { Deleted::Absent };
                assert_eq!(objects.delete_index(&inner, object, index), expected);
            }
        }
        // The object against the model.
        let (kind, len) = state(&objects, &inner, object);
        *seen.entry(kind).or_insert(0u32) += 1;
        let rank = |kind: ElementsKind| (kind as u8 / 2, kind as u8 % 2);
        assert!(rank(kind).0 >= rank(model.kind).0, "{:?} became {kind:?}", model.kind);
        assert!(kind == Dictionary || rank(kind).1 >= rank(model.kind).1, "{:?} became {kind:?}", model.kind);
        assert!(len >= model.len || kind == Dictionary, "the length went from {} to {len}", model.len);
        (model.kind, model.len) = (kind, len);
        let expected: Vec<(u32, Attributes)> = model.elements.iter().map(|(&index, &(_, a))| (index, a)).collect();
        assert_eq!(objects.own_indices(&inner, object), expected, "round {round}");
        assert!(model.elements.keys().all(|&index| index < len), "an element at or past the length {len}");
        if !kind.is_holey() {
            assert_eq!(model.elements.len() as u32, len, "a packed array with a hole");
        }
        if round % 16 == 0 {
            for (&index, &(expect, attributes)) in model.elements.iter() {
                let reader = inner.child();
                let (value, found) = objects.get_own_index(&reader, object, index).unwrap();
                assert_eq!(found, attributes);
                let read = reader.get(value);
                match expect {
                    Expect::Plain(plain) => assert_eq!(read, plain, "index {index}, round {round}"),
                    Expect::Object(number) => {
                        let (number_read, _) = objects.get_own(&reader, value, PropertyKey::string(1)).unwrap();
                        assert_eq!(reader.get(number_read), int(number));
                    }
                }
                let allowed: &[Kind] = match kind as u8 / 2 {
                    0 => &[Kind::Int32],
                    1 => &[Kind::Int32, Kind::Double],
                    _ => &[Kind::Int32, Kind::Double, Kind::Undefined, Kind::Object],
                };
                assert!(allowed.contains(&read.kind()), "{:?} in a {kind:?} array", read.kind());
            }
            assert_eq!(at(&objects, &inner, object, len), None);
        }
    }
    if !cfg!(miri) {
        for kind in [PackedInt, HoleyInt, PackedDouble, HoleyDouble, Packed, Holey, Dictionary] {
            assert!(seen.get(&kind).copied().unwrap_or(0) > 300, "{kind:?} was seen {:?} times", seen.get(&kind));
        }
        assert!(short > 5_000 && long > 300 && refused > 50, "{short} short, {long} long, {refused} refused");
    }
}
