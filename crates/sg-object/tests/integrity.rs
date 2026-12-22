//! Sealing and freezing, and an assignment whose receiver is another object. Run with `cargo test -p sg-object`.

use sg_heap::{Config, Heap, Local, Scope};
use sg_object::ElementsKind::{Dictionary, PackedInt};
use sg_object::Integrity::{self, Frozen, Sealed};
use sg_object::{
    Attributes, Deleted, Descriptor, GlobalState, Lookup, Objects, OwnProperty, PropertyKey, Root, StoreLookup, Stored,
    CLASS_ARRAY,
};
use sg_value::Value;

const PLAIN: Root = Root { proto: None, class: 0, inline_slots: 2, reserved: 0 };
const ARRAY: Root = Root { class: CLASS_ARRAY, ..PLAIN };
const LENGTH: PropertyKey = PropertyKey::string(0);
const DATA: Attributes = Attributes::DATA;
const NONE: Attributes = Attributes::DATA.without(Attributes::DATA);
const W: Attributes = Attributes::WRITABLE;
const E: Attributes = Attributes::ENUMERABLE;
const C: Attributes = Attributes::CONFIGURABLE;
const ACCESSOR: Attributes = Attributes::ACCESSOR;
const UNDEFINED: Value = Value::undefined();

/// A heap that collects every space before every allocation and poisons what it frees.
fn stressed() -> Heap<Value> {
    Heap::new(Config { nursery_bytes: 4096, stress: 1, ..Config::default() })
}

fn int(i: u32) -> Value {
    Value::int32(i as i32)
}

fn name(k: u32) -> PropertyKey {
    PropertyKey::string(k)
}

fn idx(i: u32) -> PropertyKey {
    PropertyKey::index(i).unwrap()
}

fn never(_: Local, _: Local) -> bool {
    panic!("values that are not two strings were compared as strings")
}

/// What a test sees of an own property: the value, or whether it has a getter and a setter; and the flags.
#[derive(Debug, PartialEq, Clone, Copy)]
enum Own {
    Data(Value, Attributes),
    Accessor(bool, bool, Attributes),
}

fn own(objects: &Objects, scope: &Scope<Value>, object: Local, key: PropertyKey) -> Option<Own> {
    let scope = scope.child();
    Some(match objects.get_own_property(&scope, object, key)? {
        OwnProperty::Data { value, attributes } => Own::Data(scope.get(value), attributes),
        OwnProperty::Accessor { get, set, attributes } => {
            Own::Accessor(scope.get(get).is_heap_pointer(), scope.get(set).is_heap_pointer(), attributes)
        }
    })
}

/// Gives the object a property the raw way: a name or an index, a value that is not on the heap.
fn put(objects: &Objects, scope: &Scope<Value>, object: Local, key: PropertyKey, attributes: Attributes, value: u32) {
    let value = scope.immediate(int(value));
    match key.as_index() {
        Some(index) => objects.define_index(scope, object, index, attributes, value).unwrap(),
        None => drop(objects.define_own(scope, object, key, attributes, value).unwrap()),
    }
}

/// `object[key] = value`: what `set` says.
fn assign(objects: &Objects, scope: &Scope<Value>, object: Local, key: PropertyKey, value: u32) -> &'static str {
    let scope = scope.child();
    said(objects.set(&scope, object, key, scope.immediate(int(value))).unwrap())
}

fn said(stored: Stored) -> &'static str {
    match stored {
        Stored::Done => "done",
        Stored::Refused => "refused",
        Stored::Setter(_) => "setter",
        Stored::Length => "not a length",
    }
}

/// `Reflect.set(target, key, value, receiver)`.
fn assign_to(
    objects: &Objects,
    scope: &Scope<Value>,
    target: Local,
    key: PropertyKey,
    value: Value,
    receiver: Option<Local>,
) -> &'static str {
    let scope = scope.child();
    said(objects.set_with_receiver(&scope, target, key, scope.immediate(value), receiver).unwrap())
}

fn is(objects: &Objects, scope: &Scope<Value>, object: Local, level: Integrity) -> bool {
    objects.test_integrity(scope, object, level)
}

fn extensible(objects: &Objects, scope: &Scope<Value>, object: Local) -> bool {
    objects.shapes().is_extensible(objects.shape(scope, object))
}

#[test]
fn sealing_fixes_every_property_and_freezing_also_makes_data_read_only() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    for level in [Sealed, Frozen] {
        let o = objects.create(&scope, PLAIN).unwrap();
        put(&objects, &scope, o, name(1), DATA, 1);
        put(&objects, &scope, o, name(2), E, 2);
        let pair = objects.pair(&scope, o, o).unwrap();
        objects.define_own(&scope, o, name(3), ACCESSOR.with(C), pair).unwrap();
        put(&objects, &scope, o, idx(0), DATA, 10);
        put(&objects, &scope, o, idx(5), W.with(C), 15);
        assert!(!is(&objects, &scope, o, Sealed) && !is(&objects, &scope, o, Frozen));
        objects.set_integrity(&scope, o, level).unwrap();
        let frozen = level == Frozen;
        let data = if frozen { E } else { W.with(E) };
        assert_eq!(own(&objects, &scope, o, name(1)), Some(Own::Data(int(1), data)));
        assert_eq!(own(&objects, &scope, o, name(2)), Some(Own::Data(int(2), E)));
        assert_eq!(own(&objects, &scope, o, name(3)), Some(Own::Accessor(true, true, ACCESSOR)));
        assert_eq!(own(&objects, &scope, o, idx(0)), Some(Own::Data(int(10), data)));
        assert_eq!(own(&objects, &scope, o, idx(5)), Some(Own::Data(int(15), if frozen { NONE } else { W })));
        assert!(is(&objects, &scope, o, Sealed) && !extensible(&objects, &scope, o));
        assert_eq!(is(&objects, &scope, o, Frozen), frozen);
        // No key comes or goes, by name or by index.
        assert!([name(1), name(3), idx(0), idx(5)].into_iter().all(|key| !objects.delete(&scope, o, key)));
        assert_eq!([assign(&objects, &scope, o, name(9), 9), assign(&objects, &scope, o, idx(9), 9)], ["refused"; 2]);
        let loose = Descriptor { configurable: Some(true), ..Descriptor::default() };
        assert!(!objects.define_property(&scope, o, name(1), loose, never).unwrap());
        // A value can be written in a sealed object and not in a frozen one. A setter is called in both.
        let written = if frozen { "refused" } else { "done" };
        assert_eq!([assign(&objects, &scope, o, name(1), 100), assign(&objects, &scope, o, idx(0), 100)], [written; 2]);
        assert_eq!(assign(&objects, &scope, o, name(3), 100), "setter");
        let kept = if frozen { 1 } else { 100 };
        assert_eq!(own(&objects, &scope, o, name(1)), Some(Own::Data(int(kept), data)));
        // The short way to an element is closed for good.
        assert_eq!(objects.elements_kind(&scope, o), Dictionary);
        assert!(!objects.set_index(&scope, o, 0, scope.immediate(int(7))).unwrap());
        // The same again changes nothing, the stronger after the weaker works, and the weaker undoes nothing.
        let shape = objects.shape(&scope, o);
        objects.set_integrity(&scope, o, level).unwrap();
        assert_eq!(objects.shape(&scope, o), shape);
        objects.set_integrity(&scope, o, Frozen).unwrap();
        objects.set_integrity(&scope, o, Sealed).unwrap();
        assert!(is(&objects, &scope, o, Frozen));
        assert_eq!(own(&objects, &scope, o, idx(5)), Some(Own::Data(int(15), NONE)));
    }
}

#[test]
fn objects_of_one_shape_freeze_to_one_shape_in_one_step() {
    let heap = Heap::new(Config { nursery_bytes: 4096, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let make = || {
        let object = objects.create(&scope, PLAIN).unwrap();
        (1..=300).for_each(|k| put(&objects, &scope, object, name(k), DATA, k));
        object
    };
    let (a, b, c) = (make(), make(), make());
    let before = objects.shapes().len();
    let slot = objects.shapes().lookup(objects.shape(&scope, a), name(250)).unwrap().slot;
    objects.set_integrity(&scope, a, Frozen).unwrap();
    assert_eq!(objects.shapes().len(), before + 1);
    objects.set_integrity(&scope, b, Frozen).unwrap();
    assert_eq!((objects.shapes().len(), objects.shape(&scope, a)), (before + 1, objects.shape(&scope, b)));
    objects.set_integrity(&scope, c, Sealed).unwrap();
    assert_eq!(objects.shapes().len(), before + 2);
    // Every property is where it was, with its value.
    for (object, attributes) in [(a, E), (c, W.with(E))] {
        let property = objects.shapes().lookup(objects.shape(&scope, object), name(250)).unwrap();
        assert_eq!((property.slot, property.attributes), (slot, attributes));
        assert_eq!(own(&objects, &scope, object, name(250)), Some(Own::Data(int(250), attributes)));
        assert_eq!(objects.own_keys(&scope, object).len(), 300);
    }
    // A read still caches by shape. A store to a frozen object is refused, known key or new.
    assert_eq!(objects.lookup_get(&scope, a, name(250)), Lookup::Own { slot });
    assert_eq!(objects.lookup_set(&scope, a, name(250)), StoreLookup::Refused);
    assert_eq!(objects.lookup_set(&scope, a, name(999)), StoreLookup::Refused);
    assert_eq!(objects.lookup_set(&scope, c, name(250)), StoreLookup::Own { slot });
    assert_eq!(objects.lookup_set(&scope, c, name(999)), StoreLookup::Refused);
    // An object with no elements is given no store for them.
    assert_eq!((objects.elements_kind(&scope, a), objects.elements_capacity(&scope, a)), (PackedInt, 0));
    // The shapes are still theirs after a collection.
    objects.collect(&scope);
    assert_eq!(objects.shape(&scope, a), objects.shape(&scope, b));
    assert!(is(&objects, &scope, a, Frozen) && is(&objects, &scope, c, Sealed) && !is(&objects, &scope, c, Frozen));
}

#[test]
fn what_an_object_already_is_needs_no_sealing() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    // An object with nothing in it that takes no keys is frozen.
    let empty = objects.create(&scope, PLAIN).unwrap();
    assert!(!is(&objects, &scope, empty, Sealed));
    objects.prevent_extensions(&scope, empty);
    assert!(is(&objects, &scope, empty, Sealed) && is(&objects, &scope, empty, Frozen));
    // One property decides: fixed and read-only, fixed, or neither.
    for (attributes, sealed, frozen) in [(E, true, true), (W, true, false), (C, false, false), (ACCESSOR, true, true)] {
        for key in [name(1), idx(1)] {
            let o = objects.create(&scope, PLAIN).unwrap();
            let held = match attributes == ACCESSOR {
                true => objects.pair(&scope, o, o).unwrap(),
                false => scope.immediate(int(1)),
            };
            match key.as_index() {
                Some(index) => objects.define_index(&scope, o, index, attributes, held).unwrap(),
                None => drop(objects.define_own(&scope, o, key, attributes, held).unwrap()),
            }
            assert!(!is(&objects, &scope, o, Sealed), "it still takes keys");
            objects.prevent_extensions(&scope, o);
            assert_eq!((is(&objects, &scope, o, Sealed), is(&objects, &scope, o, Frozen)), (sealed, frozen), "{key:?}");
        }
    }
    // Keys that only a longer object of the same line has are not this object's.
    let (short, long) = (objects.create(&scope, PLAIN).unwrap(), objects.create(&scope, PLAIN).unwrap());
    put(&objects, &scope, short, name(7), E, 1);
    put(&objects, &scope, long, name(7), E, 1);
    put(&objects, &scope, long, name(8), DATA, 2);
    objects.prevent_extensions(&scope, short);
    objects.prevent_extensions(&scope, long);
    assert!(is(&objects, &scope, short, Frozen) && !is(&objects, &scope, long, Sealed));
    // An element of a plain array of values can always be deleted.
    let o = objects.create(&scope, PLAIN).unwrap();
    put(&objects, &scope, o, idx(0), DATA, 1);
    objects.prevent_extensions(&scope, o);
    assert!(!is(&objects, &scope, o, Sealed));
    assert_eq!(objects.delete_index(&scope, o, 0), Deleted::Removed);
    assert!(is(&objects, &scope, o, Frozen));
}

#[test]
fn a_dictionary_is_frozen_in_place_and_a_prototypes_cells_die() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let o = objects.create(&scope, PLAIN).unwrap();
    (1..=6).for_each(|k| put(&objects, &scope, o, name(k), DATA, k));
    assert_eq!(objects.delete_own(&scope, o, name(2)), Deleted::Removed);
    let shape = objects.shape(&scope, o);
    assert!(objects.shapes().is_dictionary(shape));
    objects.set_integrity(&scope, o, Frozen).unwrap();
    assert_eq!(objects.shape(&scope, o), shape);
    assert!(is(&objects, &scope, o, Frozen) && !extensible(&objects, &scope, o));
    assert_eq!(own(&objects, &scope, o, name(5)), Some(Own::Data(int(5), E)));
    assert_eq!((own(&objects, &scope, o, name(2)), assign(&objects, &scope, o, name(2), 2)), (None, "refused"));
    // A store through a prototype was cached on the word that nothing above is read-only.
    for level in [Sealed, Frozen] {
        let proto = objects.create(&scope, PLAIN).unwrap();
        put(&objects, &scope, proto, name(1), DATA, 1);
        let child = objects.create(&scope, Root { proto: Some(objects.as_prototype(&scope, proto)), ..PLAIN }).unwrap();
        let StoreLookup::Add { cell: Some(cell), .. } = objects.lookup_set(&scope, child, name(1)) else { panic!() };
        objects.set_integrity(&scope, proto, level).unwrap();
        // Sealing changes nothing a lookup through the prototype can see; freezing does.
        assert_eq!(objects.is_valid(cell), level == Sealed);
        let after = objects.lookup_set(&scope, child, name(1));
        assert_eq!(matches!(after, StoreLookup::Refused), level == Frozen, "{after:?}");
        assert_eq!(assign(&objects, &scope, child, name(1), 5), if level == Frozen { "refused" } else { "done" });
        // The same again changes nothing, so nothing that was cached since is lost.
        let StoreLookup::Add { cell: Some(fresh), .. } = objects.lookup_set(&scope, child, name(2)) else { panic!() };
        objects.set_integrity(&scope, proto, level).unwrap();
        assert!(objects.is_valid(fresh));
    }
}

#[test]
fn freezing_the_global_object_makes_its_cells_constant() {
    for level in [Sealed, Frozen] {
        let (heap, objects) = (stressed(), Objects::new());
        let scope = heap.scope();
        let g = objects.create(&scope, PLAIN).unwrap();
        put(&objects, &scope, g, name(1), DATA, 1);
        let pair = objects.pair(&scope, g, g).unwrap();
        objects.define_own(&scope, g, name(2), ACCESSOR.with(C), pair).unwrap();
        objects.set_global_object(&scope, g);
        let cells = [1, 2, 3].map(|k| objects.global_cell(name(k)));
        // Another object's freezing is nothing to the cells.
        let other = objects.create(&scope, PLAIN).unwrap();
        put(&objects, &scope, other, name(3), DATA, 3);
        objects.set_integrity(&scope, other, Frozen).unwrap();
        assert!(matches!(objects.global_state(cells[0]), GlobalState::Mutable(_)));
        assert!(matches!(objects.global_state(cells[2]), GlobalState::Missing));
        objects.set_integrity(&scope, g, level).unwrap();
        let states = cells.map(|cell| match objects.global_state(cell) {
            GlobalState::Missing => "missing",
            GlobalState::Mutable(_) => "mutable",
            GlobalState::Constant(_) => "constant",
            GlobalState::Accessor(_) => "accessor",
        });
        let data = if level == Frozen { "constant" } else { "mutable" };
        assert_eq!(states, [data, "accessor", "missing"]);
        assert_eq!(objects.store_global(&scope, cells[0], scope.immediate(int(9))), level == Sealed);
        // A name that was missing stays so: the object takes no keys.
        assert_eq!(assign(&objects, &scope, g, name(3), 3), "refused");
        assert!(matches!(objects.global_state(cells[2]), GlobalState::Missing));
    }
}

#[test]
fn a_frozen_array_keeps_its_length_and_a_sealed_one_cannot_be_cut() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let array = |length: u32| {
        let a = objects.create_array(&scope, ARRAY, LENGTH, 0).unwrap();
        (0..length).for_each(|i| assert!(objects.set_index(&scope, a, i, scope.immediate(int(i))).unwrap()));
        a
    };
    let a = array(3);
    objects.set_integrity(&scope, a, Frozen).unwrap();
    assert!(is(&objects, &scope, a, Frozen));
    assert_eq!(own(&objects, &scope, a, LENGTH), Some(Own::Data(int(3), NONE)));
    assert_eq!(objects.elements_kind(&scope, a), Dictionary);
    assert!(!objects.set_index(&scope, a, 0, scope.immediate(int(9))).unwrap());
    let stores = [idx(0), idx(3), LENGTH].map(|key| assign(&objects, &scope, a, key, 0));
    assert_eq!((stores, objects.set_array_length(&scope, a, 0).unwrap()), (["refused"; 3], false));
    assert_eq!((objects.array_length(&scope, a), own(&objects, &scope, a, idx(2))), (3, Some(Own::Data(int(2), E))));
    // An array with nothing in it freezes the same.
    let empty = array(0);
    objects.set_integrity(&scope, empty, Frozen).unwrap();
    assert!(is(&objects, &scope, empty, Frozen) && objects.elements_kind(&scope, empty) == Dictionary);
    assert!(!objects.set_index(&scope, empty, 0, scope.immediate(int(9))).unwrap());
    assert_eq!((assign(&objects, &scope, empty, idx(0), 0), objects.array_length(&scope, empty)), ("refused", 0));
    // A sealed array's length is still writable, but no element can go, so a cut stops at once.
    let s = array(3);
    objects.set_integrity(&scope, s, Sealed).unwrap();
    assert!(is(&objects, &scope, s, Sealed) && !is(&objects, &scope, s, Frozen));
    assert_eq!(own(&objects, &scope, s, LENGTH), Some(Own::Data(int(3), W)));
    assert!(!objects.set_array_length(&scope, s, 1).unwrap());
    assert_eq!(objects.array_length(&scope, s), 3);
    assert!(objects.set_array_length(&scope, s, 5).unwrap());
    assert_eq!([assign(&objects, &scope, s, idx(0), 9), assign(&objects, &scope, s, idx(4), 9)], ["done", "refused"]);
    assert_eq!(objects.array_length(&scope, s), 5);
    assert_eq!(own(&objects, &scope, s, idx(0)), Some(Own::Data(int(9), W.with(E))));
}

#[test]
fn a_store_through_another_object_lands_on_the_receiver() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let target = objects.create(&scope, PLAIN).unwrap();
    put(&objects, &scope, target, name(1), DATA, 1);
    put(&objects, &scope, target, idx(0), DATA, 10);
    let receiver = objects.create(&scope, PLAIN).unwrap();
    // A key the target has, and one it has not: the receiver gets a plain property of its own.
    for key in [name(1), idx(0), name(7), idx(7)] {
        assert_eq!(assign_to(&objects, &scope, target, key, int(50), Some(receiver)), "done");
        assert_eq!(own(&objects, &scope, receiver, key), Some(Own::Data(int(50), DATA)));
    }
    assert_eq!(own(&objects, &scope, target, name(1)), Some(Own::Data(int(1), DATA)));
    assert_eq!((own(&objects, &scope, target, name(7)), own(&objects, &scope, target, idx(7))), (None, None));
    // A key the target inherits.
    let above = objects.create(&scope, PLAIN).unwrap();
    put(&objects, &scope, above, name(2), DATA, 2);
    let heir = objects.create(&scope, Root { proto: Some(objects.as_prototype(&scope, above)), ..PLAIN }).unwrap();
    assert_eq!(assign_to(&objects, &scope, heir, name(2), int(60), Some(receiver)), "done");
    assert_eq!(own(&objects, &scope, receiver, name(2)), Some(Own::Data(int(60), DATA)));
    assert_eq!(own(&objects, &scope, heir, name(2)), None);
    assert_eq!(own(&objects, &scope, above, name(2)), Some(Own::Data(int(2), DATA)));
    // A property the receiver has keeps its attributes and gets the value.
    put(&objects, &scope, receiver, name(3), W, 3);
    put(&objects, &scope, receiver, idx(3), W, 3);
    for key in [name(3), idx(3)] {
        assert_eq!(assign_to(&objects, &scope, target, key, int(70), Some(receiver)), "done");
        assert_eq!(own(&objects, &scope, receiver, key), Some(Own::Data(int(70), W)));
    }
    // The object as its own receiver is `set`.
    assert_eq!(assign_to(&objects, &scope, target, name(1), int(80), Some(target)), "done");
    assert_eq!(own(&objects, &scope, target, name(1)), Some(Own::Data(int(80), DATA)));
}

#[test]
fn the_receivers_own_property_can_refuse() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let target = objects.create(&scope, PLAIN).unwrap();
    let receiver = objects.create(&scope, PLAIN).unwrap();
    let pair = objects.pair(&scope, receiver, receiver).unwrap();
    for key in [name(1), idx(1)] {
        put(&objects, &scope, target, key, DATA, 1);
        put(&objects, &scope, receiver, key, E.with(C), 5);
    }
    put(&objects, &scope, target, name(2), DATA, 2);
    objects.define_own(&scope, receiver, name(2), ACCESSOR.with(C), pair).unwrap();
    put(&objects, &scope, target, idx(2), DATA, 2);
    objects.define_index(&scope, receiver, 2, ACCESSOR.with(C), pair).unwrap();
    // Read-only on the receiver, or an accessor there, whose setter is not the one to call.
    for key in [name(1), idx(1), name(2), idx(2)] {
        let before = own(&objects, &scope, receiver, key);
        assert_eq!(assign_to(&objects, &scope, target, key, int(9), Some(receiver)), "refused", "{key:?}");
        assert_eq!(own(&objects, &scope, receiver, key), before);
    }
    // A receiver that takes no keys, and one that is not an object at all.
    let closed = objects.create(&scope, PLAIN).unwrap();
    objects.prevent_extensions(&scope, closed);
    for key in [name(1), idx(1), name(8)] {
        assert_eq!(assign_to(&objects, &scope, target, key, int(9), Some(closed)), "refused");
        assert_eq!(assign_to(&objects, &scope, target, key, int(9), None), "refused");
        assert_eq!(own(&objects, &scope, closed, key), None);
    }
    assert_eq!(own(&objects, &scope, target, name(1)), Some(Own::Data(int(1), DATA)));
}

#[test]
fn what_the_target_has_decides_before_the_receiver_is_asked() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let above = objects.create(&scope, PLAIN).unwrap();
    let target = objects.create(&scope, Root { proto: Some(objects.as_prototype(&scope, above)), ..PLAIN }).unwrap();
    let receiver = objects.create(&scope, PLAIN).unwrap();
    let setter = objects.create(&scope, PLAIN).unwrap();
    let with_setter = objects.pair(&scope, scope.immediate(UNDEFINED), setter).unwrap();
    let without = objects.pair(&scope, setter, scope.immediate(UNDEFINED)).unwrap();
    // Read-only, a setter, and a getter alone: once on the target and once on its prototype.
    for (holder, base) in [(target, 0), (above, 10)] {
        put(&objects, &scope, holder, name(base + 1), E, 1);
        objects.define_own(&scope, holder, name(base + 2), ACCESSOR, with_setter).unwrap();
        objects.define_own(&scope, holder, name(base + 3), ACCESSOR, without).unwrap();
    }
    for key in (1..=3).chain(11..=13).map(name) {
        put(&objects, &scope, receiver, key, DATA, 7);
    }
    for base in [0, 10] {
        for to in [Some(receiver), None] {
            assert_eq!(assign_to(&objects, &scope, target, name(base + 1), int(9), to), "refused");
            assert_eq!(assign_to(&objects, &scope, target, name(base + 3), int(9), to), "refused");
            let inner = scope.child();
            let stored = objects.set_with_receiver(&inner, target, name(base + 2), inner.immediate(int(9)), to);
            let Stored::Setter(found) = stored.unwrap() else { panic!("the setter is the target's to call") };
            assert!(inner.is_same(found, setter));
        }
    }
    // The receiver was never written.
    assert!((1..=3).chain(11..=13).all(|k| own(&objects, &scope, receiver, name(k)) == Some(Own::Data(int(7), DATA))));
}

#[test]
fn a_receiver_that_is_an_array_keeps_its_length_right() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let target = objects.create(&scope, PLAIN).unwrap();
    let a = objects.create_array(&scope, ARRAY, LENGTH, 0).unwrap();
    assert_eq!(assign_to(&objects, &scope, target, idx(4), int(4), Some(a)), "done");
    assert_eq!((objects.array_length(&scope, a), own(&objects, &scope, a, idx(4))), (5, Some(Own::Data(int(4), DATA))));
    // The receiver's own length is what is stored to, so it cuts, and wants a length.
    assert_eq!(assign_to(&objects, &scope, target, LENGTH, int(2), Some(a)), "done");
    assert_eq!((objects.array_length(&scope, a), own(&objects, &scope, a, idx(4))), (2, None));
    assert_eq!(assign_to(&objects, &scope, target, LENGTH, UNDEFINED, Some(a)), "not a length");
    assert_eq!(objects.array_length(&scope, a), 2);
    // With the array as the target and a plain receiver, the key is a name like any other.
    let plain = objects.create(&scope, PLAIN).unwrap();
    for (value, stored) in [(int(9), int(9)), (UNDEFINED, UNDEFINED)] {
        assert_eq!(assign_to(&objects, &scope, a, LENGTH, value, Some(plain)), "done");
        assert_eq!(own(&objects, &scope, plain, LENGTH), Some(Own::Data(stored, DATA)));
    }
    assert_eq!(objects.array_length(&scope, a), 2);
    // A length that cannot change refuses whoever asks.
    let fix = Descriptor { writable: Some(false), ..Descriptor::default() };
    assert!(objects.define_property(&scope, a, LENGTH, fix, never).unwrap());
    assert_eq!(assign_to(&objects, &scope, target, LENGTH, int(0), Some(a)), "refused");
    assert_eq!(assign_to(&objects, &scope, target, idx(2), int(0), Some(a)), "refused");
    assert_eq!(assign_to(&objects, &scope, target, idx(1), int(1), Some(a)), "done");
    assert_eq!(objects.array_length(&scope, a), 2);
}

struct Random(u64);

impl Random {
    fn next(&mut self, below: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 20) % u64::from(below)) as u32
    }

    fn flag(&mut self) -> Option<bool> {
        [None, Some(false), Some(true), Some(true)][self.next(4) as usize]
    }
}

/// The keys the random test uses: four names and four indices.
const KEYS: [fn(u32) -> PropertyKey; 2] = [name, idx];
/// The prototype of each of the five objects: the first three are a chain.
const ABOVE: [Option<usize>; 5] = [Some(1), Some(2), None, None, None];

/// 100 worlds of five objects (a chain of three, a loner and an array) go through 400 random defines, deletes,
/// seals and assignments each. What an assignment or a seal should do is worked out from the objects as they are
/// just before, by the specification's steps, and then every property of every object is compared.
#[test]
fn receivers_and_integrity_agree_with_the_specification_through_random_changes() {
    let stress = if cfg!(miri) { 1 } else { 11 };
    let heap = Heap::new(Config { nursery_bytes: 4096, stress, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let (worlds, rounds) = if cfg!(miri) { (3, 60) } else { (100, 400) };
    let mut random = Random(0x2545_F491_4F6C_DD1D);
    let keys: Vec<PropertyKey> = (1..=4).flat_map(|k| KEYS.map(|key| key(k))).collect();
    // Assignments that were done, refused, or handed a setter back; those with another receiver; and seals.
    let (mut done, mut refused, mut setters, mut other, mut sealed) = (0u32, 0u32, 0u32, 0u32, 0u32);
    for _ in 0..worlds {
        let outer = scope.child();
        let function = objects.create(&outer, PLAIN).unwrap();
        let mut world: Vec<Local> = Vec::new();
        for above in ABOVE.iter().rev() {
            // Made last to first, so that a prototype is there before the object under it.
            let proto = above.map(|above| objects.as_prototype(&outer, world[ABOVE.len() - 1 - above]));
            world.push(match world.is_empty() {
                true => objects.create_array(&outer, ARRAY, LENGTH, 0).unwrap(),
                false => objects.create(&outer, Root { proto, ..PLAIN }).unwrap(),
            });
        }
        world.reverse();
        for round in 0..rounds {
            let inner = outer.child();
            let snapshot = || -> Vec<Vec<Option<Own>>> {
                let of = |&object| keys.iter().map(|&key| own(&objects, &inner, object, key)).collect();
                world.iter().map(of).collect()
            };
            let (at, key_at) = (random.next(5) as usize, random.next(8) as usize);
            let (object, key) = (world[at], keys[key_at]);
            let before = snapshot();
            let mut expected = before.clone();
            match random.next(20) {
                0..=9 => {
                    // An assignment: OrdinarySet, read off the snapshot.
                    let to = match random.next(8) {
                        0 => None,
                        1..=3 => Some(at),
                        _ => Some(random.next(5) as usize),
                    };
                    let mut holder = Some(at);
                    let found = loop {
                        match holder.map(|holder| (before[holder][key_at], ABOVE[holder])) {
                            Some((None, above)) => holder = above,
                            Some((found, _)) => break found,
                            None => break None,
                        }
                    };
                    let takes = |receiver: usize| extensible(&objects, &inner, world[receiver]);
                    let says = match (found, to) {
                        (Some(Own::Accessor(_, true, _)), _) => "setter",
                        (Some(Own::Accessor(..)), _) => "refused",
                        (Some(Own::Data(_, attributes)), _) if !attributes.contains(W) => "refused",
                        (_, None) => "refused",
                        (_, Some(receiver)) => match before[receiver][key_at] {
                            Some(Own::Data(_, attributes)) if attributes.contains(W) => {
                                expected[receiver][key_at] = Some(Own::Data(int(round), attributes));
                                "done"
                            }
                            None if takes(receiver) => {
                                expected[receiver][key_at] = Some(Own::Data(int(round), DATA));
                                "done"
                            }
                            _ => "refused",
                        },
                    };
                    let value = inner.immediate(int(round));
                    let stored = match to {
                        Some(receiver) if receiver == at && round % 2 == 0 => objects.set(&inner, object, key, value),
                        _ => objects.set_with_receiver(&inner, object, key, value, to.map(|receiver| world[receiver])),
                    };
                    let stored = stored.unwrap();
                    if let Stored::Setter(setter) = stored {
                        assert!(inner.is_same(setter, function));
                    }
                    assert_eq!(said(stored), says, "round {round}: {found:?} on {at}, receiver {to:?}");
                    match says {
                        "done" => done += 1,
                        "refused" => refused += 1,
                        _ => setters += 1,
                    }
                    other += u32::from(to.is_some_and(|receiver| receiver != at));
                }
                10..=15 => {
                    // A define changes the world; it is held against the specification in its own test.
                    fn pick<'s>(random: &mut Random, value: Local<'s>) -> Option<Local<'s>> {
                        [None, Some(value)][random.next(2) as usize]
                    }
                    let descriptor = match random.next(4) {
                        0 => Descriptor {
                            get: pick(&mut random, function),
                            set: pick(&mut random, function),
                            enumerable: random.flag(),
                            configurable: random.flag(),
                            ..Descriptor::default()
                        },
                        _ => Descriptor {
                            value: pick(&mut random, inner.immediate(int(round))),
                            writable: random.flag(),
                            enumerable: random.flag(),
                            configurable: random.flag(),
                            ..Descriptor::default()
                        },
                    };
                    objects.define_property(&inner, object, key, descriptor, never).unwrap();
                    continue;
                }
                16..=17 => {
                    objects.delete(&inner, object, key);
                    continue;
                }
                18 if random.next(10) == 0 => {
                    let level = [Sealed, Frozen][random.next(2) as usize];
                    objects.set_integrity(&inner, object, level).unwrap();
                    for own in expected[at].iter_mut().flatten() {
                        *own = match *own {
                            Own::Data(value, attributes) if level == Frozen => {
                                Own::Data(value, attributes.without(C).without(W))
                            }
                            Own::Data(value, attributes) => Own::Data(value, attributes.without(C)),
                            Own::Accessor(get, set, attributes) => Own::Accessor(get, set, attributes.without(C)),
                        };
                    }
                    assert!(is(&objects, &inner, object, level), "round {round}");
                    assert!(!extensible(&objects, &inner, object), "round {round}");
                    sealed += 1;
                }
                19 if random.next(8) == 0 => objects.prevent_extensions(&inner, object),
                _ => continue,
            }
            assert_eq!(snapshot(), expected, "round {round}, object {at}, key {key:?}");
            let array = world[4];
            let highest = objects.own_indices(&inner, array).last().map_or(0, |&(index, _)| index + 1);
            assert!(objects.array_length(&inner, array) >= highest, "round {round}");
        }
    }
    if !cfg!(miri) {
        let seen = (done, refused, setters, other, sealed);
        assert!(done > 4_000 && refused > 5_000 && setters > 800 && other > 4_000 && sealed > 100, "{seen:?}");
    }
}
