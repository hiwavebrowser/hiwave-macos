//! Properties with their attributes checked: define, get own, delete, assign, and the order of keys.
//! Run with `cargo test -p sg-object`.

use sg_heap::{Config, Heap, Local, OutOfMemory, Scope};
use sg_object::{
    Attributes, Descriptor, ElementsKind, Found, Lookup, Objects, OwnProperty, PropertyKey, Root, Stored, KIND_PAIR,
};
use sg_value::Value;
use std::collections::BTreeMap;

const PLAIN: Root = Root { proto: None, class: 0, inline_slots: 2, reserved: 0 };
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

fn index(i: u32) -> PropertyKey {
    PropertyKey::index(i).unwrap()
}

/// A name and an index: everything is true of both.
const BOTH: [fn(u32) -> PropertyKey; 2] = [name, index];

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

fn never(_: Local, _: Local) -> bool {
    panic!("values that are not two strings were compared as strings")
}

fn define(objects: &Objects, scope: &Scope<Value>, object: Local, key: PropertyKey, descriptor: Descriptor) -> bool {
    objects.define_property(scope, object, key, descriptor, never).unwrap()
}

/// A descriptor with a value and the three flags.
fn data<'s>(scope: &'s Scope<Value>, value: Value, attributes: Attributes) -> Descriptor<'s> {
    Descriptor {
        value: Some(scope.immediate(value)),
        writable: Some(attributes.contains(W)),
        enumerable: Some(attributes.contains(E)),
        configurable: Some(attributes.contains(C)),
        ..Descriptor::default()
    }
}

fn object<'s>(objects: &Objects, scope: &'s Scope<Value>, proto: Option<Local>) -> Local<'s> {
    let proto = proto.map(|proto| objects.as_prototype(scope, proto));
    objects.create(scope, Root { proto, ..PLAIN }).unwrap()
}

#[test]
fn a_pair_holds_a_getter_and_a_setter() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let (f, undefined) = (object(&objects, &scope, None), scope.immediate(UNDEFINED));
    let pair = objects.pair(&scope, f, undefined).unwrap();
    assert_eq!((scope.kind(pair), scope.slots(pair)), (KIND_PAIR, 2));
    assert!(scope.is_same(objects.getter(&scope, pair), f));
    assert_eq!(scope.get(objects.setter(&scope, pair)), UNDEFINED);
}

#[test]
fn a_new_property_gets_false_for_what_the_descriptor_leaves_out() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let (f, g) = (object(&objects, &scope, None), object(&objects, &scope, None));
    for key in BOTH {
        let o = object(&objects, &scope, None);
        assert_eq!(own(&objects, &scope, o, key(0)), None);
        assert!(define(&objects, &scope, o, key(0), Descriptor::default()));
        assert_eq!(own(&objects, &scope, o, key(0)), Some(Own::Data(UNDEFINED, NONE)));
        let five = Descriptor { value: Some(scope.immediate(int(5))), enumerable: Some(true), ..Descriptor::default() };
        assert!(define(&objects, &scope, o, key(1), five));
        assert_eq!(own(&objects, &scope, o, key(1)), Some(Own::Data(int(5), E)));
        assert!(define(&objects, &scope, o, key(2), Descriptor { get: Some(f), ..Descriptor::default() }));
        assert_eq!(own(&objects, &scope, o, key(2)), Some(Own::Accessor(true, false, ACCESSOR)));
        let setter = Descriptor { set: Some(g), configurable: Some(true), ..Descriptor::default() };
        assert!(define(&objects, &scope, o, key(3), setter));
        assert_eq!(own(&objects, &scope, o, key(3)), Some(Own::Accessor(false, true, ACCESSOR.with(C))));
        // The functions are the ones that were given.
        let Some(OwnProperty::Accessor { get, .. }) = objects.get_own_property(&scope, o, key(2)) else { panic!() };
        let Some(OwnProperty::Accessor { set, .. }) = objects.get_own_property(&scope, o, key(3)) else { panic!() };
        assert!(scope.is_same(get, f) && scope.is_same(set, g));
        let keys: Vec<_> = (0..4).map(key).collect();
        assert_eq!(objects.own_property_keys(&scope, o), keys);
    }
    // An element that is plain data stays in an array; any other makes a dictionary.
    let o = object(&objects, &scope, None);
    assert!(define(&objects, &scope, o, index(0), data(&scope, int(7), DATA)));
    assert_eq!(objects.elements_kind(&scope, o), ElementsKind::PackedInt);
    assert!(define(&objects, &scope, o, index(1), data(&scope, int(7), DATA.without(E))));
    assert_eq!(objects.elements_kind(&scope, o), ElementsKind::Dictionary);
}

#[test]
#[should_panic(expected = "both")]
fn a_descriptor_with_a_value_and_a_getter_is_refused_loudly() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let o = object(&objects, &scope, None);
    let both = Descriptor { value: Some(o), get: Some(o), ..Descriptor::default() };
    define(&objects, &scope, o, name(1), both);
}

#[test]
fn an_object_that_takes_no_new_keys_refuses_a_new_property_only() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    for key in BOTH {
        let o = object(&objects, &scope, None);
        assert!(define(&objects, &scope, o, key(0), data(&scope, int(1), DATA)));
        objects.prevent_extensions(&scope, o);
        assert!(!define(&objects, &scope, o, key(1), data(&scope, int(1), DATA)));
        assert!(!define(&objects, &scope, o, key(1), Descriptor { get: Some(o), ..Descriptor::default() }));
        assert_eq!(own(&objects, &scope, o, key(1)), None);
        assert!(define(&objects, &scope, o, key(0), data(&scope, int(2), W)));
        assert_eq!(own(&objects, &scope, o, key(0)), Some(Own::Data(int(2), W)));
        assert_eq!(objects.own_property_keys(&scope, o), [key(0)]);
    }
}

/// One field of a descriptor, for the table below. `F` and `G` are two functions.
#[derive(Clone, Copy, Debug)]
enum Field {
    Nothing,
    Configurable(bool),
    Enumerable(bool),
    Writable(bool),
    Is(Value),
    GetF,
    GetG,
    SetG,
    SetUndefined,
}

fn field<'s>(scope: &'s Scope<Value>, field: Field, f: Local<'s>, g: Local<'s>) -> Descriptor<'s> {
    let none = Descriptor::default();
    match field {
        Field::Nothing => none,
        Field::Configurable(is) => Descriptor { configurable: Some(is), ..none },
        Field::Enumerable(is) => Descriptor { enumerable: Some(is), ..none },
        Field::Writable(is) => Descriptor { writable: Some(is), ..none },
        Field::Is(value) => Descriptor { value: Some(scope.immediate(value)), ..none },
        Field::GetF => Descriptor { get: Some(f), ..none },
        Field::GetG => Descriptor { get: Some(g), ..none },
        Field::SetG => Descriptor { set: Some(g), ..none },
        Field::SetUndefined => Descriptor { set: Some(scope.immediate(UNDEFINED)), ..none },
    }
}

#[test]
fn a_property_that_is_not_configurable_refuses_every_change_that_could_be_seen() {
    use Field::*;
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let (f, g) = (object(&objects, &scope, None), object(&objects, &scope, None));
    // The property as it starts: 0 read-only and enumerable, 1 writable and hidden, 2 a getter `f` and no setter.
    let cases: &[(u8, Field, bool)] = &[
        (0, Nothing, true),
        (0, Configurable(true), false),
        (0, Configurable(false), true),
        (0, Enumerable(false), false),
        (0, Enumerable(true), true),
        (0, GetF, false),
        (0, SetUndefined, false),
        (0, Writable(true), false),
        (0, Writable(false), true),
        (0, Is(int(1)), true),
        (0, Is(Value::from_f64(1.0)), true),
        (0, Is(int(2)), false),
        (0, Is(UNDEFINED), false),
        (1, Is(int(2)), true),
        (1, Writable(false), true),
        (1, Writable(true), true),
        (1, Enumerable(true), false),
        (1, Configurable(true), false),
        (1, SetG, false),
        (2, GetF, true),
        (2, GetG, false),
        (2, SetUndefined, true),
        (2, SetG, false),
        (2, Is(int(1)), false),
        (2, Writable(false), false),
        (2, Enumerable(true), false),
        (2, Enumerable(false), true),
        (2, Configurable(true), false),
    ];
    for key in BOTH {
        for &(start, change, allowed) in cases {
            let inner = scope.child();
            let o = object(&objects, &inner, None);
            let first = match start {
                0 => data(&inner, int(1), E),
                1 => data(&inner, int(1), W),
                _ => Descriptor { get: Some(f), ..Descriptor::default() },
            };
            assert!(define(&objects, &inner, o, key(4), first));
            let before = own(&objects, &inner, o, key(4)).unwrap();
            let done = define(&objects, &inner, o, key(4), field(&inner, change, f, g));
            assert_eq!(done, allowed, "{change:?} on property {start}");
            let after = own(&objects, &inner, o, key(4)).unwrap();
            match (start, change) {
                (1, Is(_)) => assert_eq!(after, Own::Data(int(2), W)),
                (1, Writable(false)) => assert_eq!(after, Own::Data(int(1), NONE)),
                (0, Is(value)) if allowed => assert!(matches!(after, Own::Data(now, a) if a == E && now == value)),
                _ => assert_eq!(after, before, "{change:?} on property {start}"),
            }
            if start == 2 {
                let found = objects.get_own_property(&inner, o, key(4));
                assert!(matches!(found, Some(OwnProperty::Accessor { get, .. }) if inner.is_same(get, f)));
            }
        }
    }
}

#[test]
fn the_same_value_is_not_the_same_bits() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let strings: Vec<Local> = (0..2).map(|_| scope.alloc(sg_heap::STRING, 1).unwrap()).collect();
    let fixed = |value| Descriptor { value: Some(value), ..Descriptor::default() };
    let is = |value| fixed(scope.immediate(value));
    let (nan, zero, minus_zero) = (Value::from_f64(f64::NAN), int(0), Value::from_f64(-0.0));
    for key in BOTH {
        let o = object(&objects, &scope, None);
        // Each is read-only and not configurable, so a define passes only with the same value.
        assert!(define(&objects, &scope, o, key(0), is(nan)));
        assert!(define(&objects, &scope, o, key(1), is(zero)));
        assert!(define(&objects, &scope, o, key(2), fixed(strings[0])));
        assert!(define(&objects, &scope, o, key(0), is(nan)) && !define(&objects, &scope, o, key(0), is(zero)));
        assert!(!define(&objects, &scope, o, key(1), is(minus_zero)));
        assert!(define(&objects, &scope, o, key(1), is(Value::from_f64(0.0))));
        assert!(!define(&objects, &scope, o, key(1), fixed(strings[0])));
        // One string against itself needs no question. Two strings are the caller's to compare.
        assert!(define(&objects, &scope, o, key(2), fixed(strings[0])));
        assert!(!define(&objects, &scope, o, key(2), is(int(1))) && !define(&objects, &scope, o, key(2), fixed(o)));
        for answer in [false, true] {
            let mut asked = 0;
            let ask = |a: Local, b: Local| {
                asked += 1;
                assert!(scope.is_same(a, strings[1]) != scope.is_same(b, strings[1]));
                answer
            };
            assert_eq!(objects.define_property(&scope, o, key(2), fixed(strings[1]), ask), Ok(answer));
            assert_eq!(asked, 1);
        }
    }
}

#[test]
fn a_configurable_property_changes_between_data_and_accessor_and_keeps_its_place() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let (f, g) = (object(&objects, &scope, None), object(&objects, &scope, None));
    for key in BOTH {
        let o = object(&objects, &scope, None);
        (0..3).for_each(|k| assert!(define(&objects, &scope, o, key(k), data(&scope, int(k), DATA))));
        let read = || own(&objects, &scope, o, key(1));
        assert!(define(&objects, &scope, o, key(1), Descriptor { get: Some(f), ..Descriptor::default() }));
        assert_eq!(read(), Some(Own::Accessor(true, false, ACCESSOR.with(E).with(C))));
        // A setter is added and the getter stays.
        assert!(define(&objects, &scope, o, key(1), Descriptor { set: Some(g), ..Descriptor::default() }));
        assert_eq!(read(), Some(Own::Accessor(true, true, ACCESSOR.with(E).with(C))));
        let found = objects.get_own_property(&scope, o, key(1));
        let Some(OwnProperty::Accessor { get, set, .. }) = found else { panic!("not an accessor") };
        assert!(scope.is_same(get, f) && scope.is_same(set, g));
        // Back to data: read-only unless the descriptor says otherwise.
        let three = Descriptor { value: Some(scope.immediate(int(3))), ..Descriptor::default() };
        assert!(define(&objects, &scope, o, key(1), three));
        assert_eq!(read(), Some(Own::Data(int(3), E.with(C))));
        assert!(define(&objects, &scope, o, key(1), Descriptor { enumerable: Some(false), ..Descriptor::default() }));
        assert_eq!(read(), Some(Own::Data(int(3), C)));
        assert!(define(&objects, &scope, o, key(1), Descriptor { writable: Some(true), ..Descriptor::default() }));
        assert_eq!(read(), Some(Own::Data(int(3), C.with(W))));
        // From data with only a flag named: the value an accessor never had is `undefined`.
        assert!(define(&objects, &scope, o, key(2), Descriptor { get: Some(f), ..Descriptor::default() }));
        assert!(define(&objects, &scope, o, key(2), Descriptor { writable: Some(true), ..Descriptor::default() }));
        assert_eq!(own(&objects, &scope, o, key(2)), Some(Own::Data(UNDEFINED, DATA)));
        assert_eq!(objects.own_property_keys(&scope, o), [key(0), key(1), key(2)]);
    }
}

#[test]
fn a_delete_is_refused_for_a_property_that_is_not_configurable() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    for key in BOTH {
        let o = object(&objects, &scope, None);
        assert!(define(&objects, &scope, o, key(0), data(&scope, int(0), DATA)));
        assert!(define(&objects, &scope, o, key(1), data(&scope, int(1), W.with(E))));
        assert!(define(&objects, &scope, o, key(2), Descriptor { get: Some(o), ..Descriptor::default() }));
        assert!(objects.delete(&scope, o, key(0)) && objects.delete(&scope, o, key(0)));
        assert!(!objects.delete(&scope, o, key(1)) && !objects.delete(&scope, o, key(2)));
        assert!(objects.delete(&scope, o, key(9)));
        assert_eq!(objects.own_property_keys(&scope, o), [key(1), key(2)]);
        assert_eq!(own(&objects, &scope, o, key(1)), Some(Own::Data(int(1), W.with(E))));
    }
}

#[test]
fn own_keys_are_indices_going_up_then_names_then_symbols() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let o = object(&objects, &scope, None);
    let symbol = PropertyKey::symbol;
    for key in [name(5), symbol(2), index(40), name(1), index(3), symbol(1), index(4_000_000), name(9), index(0)] {
        assert!(define(&objects, &scope, o, key, data(&scope, int(0), DATA)));
    }
    let order = [index(0), index(3), index(40), index(4_000_000), name(5), name(1), name(9), symbol(2), symbol(1)];
    assert_eq!(objects.own_property_keys(&scope, o), order);
    // A name that goes and comes back is the newest name.
    assert!(objects.delete(&scope, o, name(5)) && define(&objects, &scope, o, name(5), data(&scope, int(0), DATA)));
    let order = [index(0), index(3), index(40), index(4_000_000), name(1), name(9), name(5), symbol(2), symbol(1)];
    assert_eq!(objects.own_property_keys(&scope, o), order);
}

#[test]
fn an_index_is_read_through_the_prototypes_like_a_name() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let top = object(&objects, &scope, None);
    let middle = object(&objects, &scope, Some(top));
    let o = object(&objects, &scope, Some(middle));
    assert!(define(&objects, &scope, top, index(1), data(&scope, int(10), DATA)));
    assert!(define(&objects, &scope, top, index(0), data(&scope, int(5), DATA)));
    assert!(define(&objects, &scope, middle, index(3), Descriptor { get: Some(top), ..Descriptor::default() }));
    assert!(define(&objects, &scope, o, index(0), data(&scope, int(7), DATA)));
    assert!(define(&objects, &scope, o, index(2), data(&scope, int(8), DATA)));
    let read = |i| match objects.get(&scope, o, index(i)) {
        Found::Data(value) => Some(scope.get(value)),
        Found::Accessor(_) => Some(int(999)),
        Found::Absent => None,
    };
    // Its own, a hole filled from the top, its own, the accessor in the middle, nothing.
    let expected = [Some(int(7)), Some(int(10)), Some(int(8)), Some(int(999)), None];
    assert_eq!([read(0), read(1), read(2), read(3), read(4)], expected);
    let Found::Accessor(pair) = objects.get(&scope, o, index(3)) else { panic!("not an accessor") };
    assert!(scope.is_same(objects.getter(&scope, pair), top));
}

/// What `set` came to, for comparing.
#[derive(Debug, PartialEq)]
enum Came {
    Done,
    Refused,
    Setter,
}

#[test]
fn an_assignment_is_decided_by_the_nearest_property() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let g = object(&objects, &scope, None);
    let getter_only = Descriptor { get: Some(g), configurable: Some(true), ..Descriptor::default() };
    let with_setter = Descriptor { set: Some(g), configurable: Some(true), ..Descriptor::default() };
    for key in BOTH {
        // The property is on the object itself (0), on its prototype (1), or on the prototype above that (2).
        for depth in 0..3 {
            let inner = scope.child();
            let top = object(&objects, &inner, None);
            let middle = object(&objects, &inner, Some(top));
            let o = object(&objects, &inner, Some(middle));
            let holder = [o, middle, top][depth];
            let assign = |k: u32| {
                let value = inner.immediate(int(77));
                match objects.set(&inner, o, key(k), value).unwrap() {
                    Stored::Done => Came::Done,
                    Stored::Refused => Came::Refused,
                    Stored::Setter(setter) => {
                        assert!(inner.is_same(setter, g));
                        Came::Setter
                    }
                    Stored::Length => panic!("no object here is an array"),
                }
            };
            let read = |object, k: u32| own(&objects, &inner, object, key(k));
            assert!(define(&objects, &inner, holder, key(1), data(&inner, int(1), W)));
            assert!(define(&objects, &inner, holder, key(2), data(&inner, int(2), E.with(C))));
            assert!(define(&objects, &inner, holder, key(3), getter_only));
            assert!(define(&objects, &inner, holder, key(4), with_setter));
            // A writable one is written where it is, if it is the object's own; else the object gets its own.
            assert_eq!(assign(1), Came::Done);
            let expected = if depth == 0 { Own::Data(int(77), W) } else { Own::Data(int(77), DATA) };
            assert_eq!(read(o, 1), Some(expected));
            assert_eq!(read(holder, 1), Some(if depth == 0 { expected } else { Own::Data(int(1), W) }));
            // A read-only one, or a getter alone, refuses wherever it is. A setter is handed back.
            assert_eq!([assign(2), assign(3), assign(4)], [Came::Refused, Came::Refused, Came::Setter]);
            assert_eq!(read(holder, 2), Some(Own::Data(int(2), E.with(C))));
            if depth > 0 {
                assert_eq!([read(o, 2), read(o, 3), read(o, 4)], [None, None, None]);
            }
            // Nothing anywhere: a new plain property, unless the object takes none.
            assert_eq!((assign(5), read(o, 5)), (Came::Done, Some(Own::Data(int(77), DATA))));
            objects.prevent_extensions(&inner, o);
            assert_eq!((assign(6), read(o, 6)), (Came::Refused, None));
            assert_eq!((assign(5), assign(4)), (Came::Done, Came::Setter));
            // One it would have to copy down from a prototype is new as well.
            assert!(define(&objects, &inner, top, key(7), data(&inner, int(1), DATA)));
            assert_eq!((assign(7), read(o, 7)), (Came::Refused, None));
        }
    }
}

#[test]
fn an_element_on_a_prototype_ends_the_short_way_for_new_indices() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let value = scope.immediate(int(1));
    let proto = object(&objects, &scope, None);
    let o = object(&objects, &scope, Some(proto));
    assert!(objects.set_index(&scope, o, 0, value).unwrap());
    // Names on a prototype, and elements on what is no prototype, change nothing.
    assert!(define(&objects, &scope, proto, name(1), data(&scope, int(1), DATA)));
    assert!(!objects.any_prototype_has_elements());
    assert!(define(&objects, &scope, proto, index(1), data(&scope, int(5), E.with(C))));
    assert!(objects.any_prototype_has_elements());
    // What the object has is still written the short way; a new index is not.
    assert!(objects.set_index(&scope, o, 0, value).unwrap());
    assert!(!objects.set_index(&scope, o, 1, value).unwrap() && !objects.set_index(&scope, o, 2, value).unwrap());
    assert!(matches!(objects.set(&scope, o, index(1), value).unwrap(), Stored::Refused));
    assert!(matches!(objects.set(&scope, o, index(2), value).unwrap(), Stored::Done));
    // The long way does not turn an array into a dictionary.
    assert_eq!(objects.own_property_keys(&scope, o), [index(0), index(2)]);
    assert_eq!(objects.elements_kind(&scope, o), ElementsKind::HoleyInt);
    // An object that has elements when it becomes a prototype counts too.
    let other = Objects::new();
    let array = object(&other, &scope, None);
    assert!(other.set_index(&scope, array, 0, value).unwrap());
    let plain = object(&other, &scope, None);
    other.as_prototype(&scope, plain);
    assert!(!other.any_prototype_has_elements());
    other.as_prototype(&scope, array);
    assert!(other.any_prototype_has_elements());
}

#[test]
fn a_define_on_a_prototype_kills_cells_only_when_a_lookup_could_change() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let proto = object(&objects, &scope, None);
    let o = object(&objects, &scope, Some(proto));
    assert!(define(&objects, &scope, proto, name(1), data(&scope, int(1), DATA)));
    let cell = || match objects.lookup_get(&scope, o, name(1)) {
        Lookup::Proto { cell, .. } | Lookup::Getter { cell: Some(cell), .. } => cell,
        other => panic!("{other:?}"),
    };
    let first = cell();
    let value = Descriptor { value: Some(scope.immediate(int(2))), ..Descriptor::default() };
    assert!(define(&objects, &scope, proto, name(1), value));
    assert!(matches!(objects.set(&scope, proto, name(1), scope.immediate(int(3))).unwrap(), Stored::Done));
    assert!(objects.is_valid(first), "a new value is read from the slot");
    assert!(define(&objects, &scope, proto, name(1), Descriptor { enumerable: Some(false), ..Descriptor::default() }));
    assert!(!objects.is_valid(first));
    let second = cell();
    assert!(define(&objects, &scope, proto, name(1), Descriptor { get: Some(o), ..Descriptor::default() }));
    assert!(!objects.is_valid(second));
    // The getter is read from the pair each time, so another getter in the same pair kills nothing.
    let third = cell();
    assert!(define(&objects, &scope, proto, name(1), Descriptor { get: Some(proto), ..Descriptor::default() }));
    assert!(objects.is_valid(third));
    assert!(matches!(objects.set(&scope, proto, name(2), scope.immediate(int(3))).unwrap(), Stored::Done));
    assert!(!objects.is_valid(third));
}

#[test]
fn when_there_is_no_memory_for_a_pair_nothing_is_defined() {
    let heap = Heap::new(Config { nursery_bytes: 4096, max_old_bytes: 300 << 10, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let o = object(&objects, &scope, None);
    assert!(define(&objects, &scope, o, name(1), data(&scope, int(1), DATA)));
    // Fill the heap with arrays that stay alive.
    while scope.alloc(sg_object::KIND_STORE, 100).is_ok() {}
    for key in BOTH {
        let getter = Descriptor { get: Some(o), ..Descriptor::default() };
        assert_eq!(objects.define_property(&scope, o, key(2), getter, never), Err(OutOfMemory));
        assert_eq!(objects.define_property(&scope, o, name(1), getter, never), Err(OutOfMemory));
        assert_eq!(own(&objects, &scope, o, key(2)), None);
    }
    assert_eq!(own(&objects, &scope, o, name(1)), Some(Own::Data(int(1), DATA)));
}

// The model: `ValidateAndApplyPropertyDescriptor` of the language specification, written out on plain data.

#[derive(Clone, Copy, PartialEq, Debug)]
enum Val {
    Plain(Value),
    /// One of three strings; the first two have the same text.
    Text(usize),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Model {
    Data { value: Val, writable: bool, enumerable: bool, configurable: bool },
    /// The getter and the setter are one of two functions, or none.
    Accessor { get: Option<usize>, set: Option<usize>, enumerable: bool, configurable: bool },
}

#[derive(Clone, Copy, Default, Debug)]
struct Change {
    value: Option<Val>,
    get: Option<Option<usize>>,
    set: Option<Option<usize>>,
    writable: Option<bool>,
    enumerable: Option<bool>,
    configurable: Option<bool>,
}

fn same_value(a: Val, b: Val) -> bool {
    let number = |value: Value| value.as_int32().map(f64::from).or(value.as_f64());
    match (a, b) {
        (Val::Text(a), Val::Text(b)) => a / 2 == b / 2,
        (Val::Plain(a), Val::Plain(b)) => match (number(a), number(b)) {
            (Some(a), Some(b)) => a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()),
            (None, None) => a == b,
            _ => false,
        },
        _ => false,
    }
}

/// The property after the change, or `None` if the change is refused.
fn validate_and_apply(current: Option<Model>, extensible: bool, change: Change) -> Option<Model> {
    let is_accessor = change.get.is_some() || change.set.is_some();
    let is_data = change.value.is_some() || change.writable.is_some();
    let Some(current) = current else {
        let (enumerable, configurable) = (change.enumerable.unwrap_or(false), change.configurable.unwrap_or(false));
        return extensible.then_some(match is_accessor {
            true => Model::Accessor { get: change.get.flatten(), set: change.set.flatten(), enumerable, configurable },
            false => Model::Data {
                value: change.value.unwrap_or(Val::Plain(UNDEFINED)),
                writable: change.writable.unwrap_or(false),
                enumerable,
                configurable,
            },
        });
    };
    let (Model::Data { enumerable, configurable, .. } | Model::Accessor { enumerable, configurable, .. }) = current;
    if !configurable {
        if change.configurable == Some(true) || change.enumerable.is_some_and(|e| e != enumerable) {
            return None;
        }
        match current {
            Model::Data { .. } if is_accessor => return None,
            Model::Accessor { .. } if is_data => return None,
            Model::Accessor { get, set, .. } => {
                if change.get.is_some_and(|g| g != get) || change.set.is_some_and(|s| s != set) {
                    return None;
                }
            }
            Model::Data { value, writable: false, .. } => {
                if change.writable == Some(true) || change.value.is_some_and(|v| !same_value(v, value)) {
                    return None;
                }
            }
            Model::Data { .. } => {}
        }
    }
    let enumerable = change.enumerable.unwrap_or(enumerable);
    let configurable = change.configurable.unwrap_or(configurable);
    Some(match current {
        Model::Data { .. } if is_accessor => {
            Model::Accessor { get: change.get.flatten(), set: change.set.flatten(), enumerable, configurable }
        }
        Model::Accessor { .. } if is_data => Model::Data {
            value: change.value.unwrap_or(Val::Plain(UNDEFINED)),
            writable: change.writable.unwrap_or(false),
            enumerable,
            configurable,
        },
        Model::Data { value, writable, .. } => Model::Data {
            value: change.value.unwrap_or(value),
            writable: change.writable.unwrap_or(writable),
            enumerable,
            configurable,
        },
        Model::Accessor { get, set, .. } => {
            Model::Accessor { get: change.get.unwrap_or(get), set: change.set.unwrap_or(set), enumerable, configurable }
        }
    })
}

struct Random(u64);

impl Random {
    fn next(&mut self, below: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 20) % u64::from(below)) as u32
    }

    fn maybe<T>(&mut self, percent: u32, value: impl FnOnce(&mut Self) -> T) -> Option<T> {
        (self.next(100) < percent).then(|| value(self))
    }
}

/// Random defines and deletes on names, symbols and indices, each checked against the model above.
#[test]
fn defines_agree_with_the_specification_through_random_changes() {
    let stress = if cfg!(miri) { 1 } else { 5 };
    let heap = Heap::new(Config { nursery_bytes: 4096, stress, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let rounds = if cfg!(miri) { 300 } else { 40_000 };
    let mut random = Random(0x2545_F491_4F6C_DD1D);
    let functions: Vec<Local> = (0..2).map(|_| object(&objects, &scope, None)).collect();
    let texts: Vec<Local> = (0..3).map(|_| scope.alloc(sg_heap::STRING, 1).unwrap()).collect();
    let plain = [int(1), Value::from_f64(1.0), int(0), Value::from_f64(-0.0), Value::from_f64(f64::NAN), UNDEFINED];
    let keys = (0..4).map(name).chain((0..4).map(index)).chain((0..2).map(PropertyKey::symbol));
    let keys: Vec<PropertyKey> = keys.collect();
    let o = scope.immediate(UNDEFINED);
    // Names and symbols in the order they were added, and indices in theirs.
    let mut named: Vec<(PropertyKey, Model)> = Vec::new();
    let mut indexed: BTreeMap<u32, Model> = BTreeMap::new();
    let mut extensible = true;
    let (mut accepted, mut refused, mut asked, mut deleted) = (0, 0, 0, 0);
    for round in 0..rounds {
        if round % 150 == 0 {
            scope.assign(o, object(&objects, &scope.child(), None));
            named.clear();
            indexed.clear();
            extensible = true;
        }
        let inner = scope.child();
        let which = |local: Local, of: &[Local]| of.iter().position(|&one| inner.is_same(one, local));
        let key = keys[random.next(keys.len() as u32) as usize];
        let current = match key.as_index() {
            Some(index) => indexed.get(&index).copied(),
            None => named.iter().find(|(k, _)| *k == key).map(|&(_, model)| model),
        };
        let mut put = |model: Option<Model>| match (key.as_index(), model) {
            (Some(index), Some(model)) => drop(indexed.insert(index, model)),
            (Some(index), None) => drop(indexed.remove(&index)),
            (None, Some(model)) => match named.iter_mut().find(|(k, _)| *k == key) {
                Some(entry) => entry.1 = model,
                None => named.push((key, model)),
            },
            (None, None) => named.retain(|(k, _)| *k != key),
        };
        match random.next(100) {
            0..=84 => {
                let mut change = Change {
                    enumerable: random.maybe(30, |r| r.next(2) == 0),
                    configurable: random.maybe(60, |r| r.next(4) != 0),
                    ..Change::default()
                };
                match random.next(5) {
                    0 | 1 => {
                        change.value = random.maybe(60, |r| match r.next(9) {
                            text @ 6..=8 => Val::Text(text as usize - 6),
                            other => Val::Plain(plain[other as usize]),
                        });
                        change.writable = random.maybe(50, |r| r.next(2) == 0);
                    }
                    2 | 3 => {
                        change.get = random.maybe(60, |r| Some(r.next(3) as usize).filter(|&f| f < 2));
                        change.set = random.maybe(40, |r| Some(r.next(3) as usize).filter(|&f| f < 2));
                    }
                    _ => {}
                }
                let function = |f: Option<usize>| f.map_or(inner.immediate(UNDEFINED), |f| functions[f]);
                let descriptor = Descriptor {
                    value: change.value.map(|value| match value {
                        Val::Plain(value) => inner.immediate(value),
                        Val::Text(text) => texts[text],
                    }),
                    get: change.get.map(function),
                    set: change.set.map(function),
                    writable: change.writable,
                    enumerable: change.enumerable,
                    configurable: change.configurable,
                };
                let ask = |a: Local, b: Local| {
                    asked += 1;
                    which(a, &texts).unwrap() / 2 == which(b, &texts).unwrap() / 2
                };
                let done = objects.define_property(&inner, o, key, descriptor, ask).unwrap();
                let expected = validate_and_apply(current, extensible, change);
                assert_eq!(done, expected.is_some(), "round {round}: {change:?} on {current:?}");
                match expected {
                    Some(model) => (put(Some(model)), accepted += 1).1,
                    None => refused += 1,
                }
            }
            85..=97 => {
                let configurable = !matches!(
                    current,
                    Some(Model::Data { configurable: false, .. } | Model::Accessor { configurable: false, .. })
                );
                assert_eq!(objects.delete(&inner, o, key), configurable, "round {round}: delete of {current:?}");
                if configurable {
                    put(None);
                    deleted += u32::from(current.is_some());
                }
            }
            // Late in the object's life, so that most of it is spent taking new keys.
            _ if round % 150 > 110 => {
                objects.prevent_extensions(&inner, o);
                extensible = false;
            }
            _ => {}
        }
        // The object against the model: this key every round, all of them now and then.
        let check = |key: PropertyKey, model: Option<Model>| {
            let reader = inner.child();
            let found = objects.get_own_property(&reader, o, key).map(|found| match found {
                OwnProperty::Data { value, attributes } => {
                    let read = reader.get(value);
                    let value = which(value, &texts).map_or(Val::Plain(read), Val::Text);
                    assert!(!attributes.contains(ACCESSOR));
                    (Some(value), None, attributes)
                }
                OwnProperty::Accessor { get, set, attributes } => {
                    assert!(attributes.contains(ACCESSOR) && !attributes.contains(W));
                    (None, Some((which(get, &functions), which(set, &functions))), attributes)
                }
            });
            let flags = |w: bool, e: bool, c: bool| {
                [(w, W), (e, E), (c, C)].into_iter().filter(|(on, _)| *on).fold(NONE, |all, (_, flag)| all.with(flag))
            };
            match (found, model) {
                (None, None) => {}
                (Some((Some(read), None, attributes)), Some(data @ Model::Data { .. })) => {
                    let Model::Data { value, writable, enumerable, configurable } = data else { unreachable!() };
                    let (e, c) = (enumerable, configurable);
                    assert!(same_value(read, value), "round {round}: {read:?} is not {value:?}");
                    assert_eq!(attributes, flags(writable, e, c), "round {round}");
                }
                (Some((None, Some(pair), attributes)), Some(accessor @ Model::Accessor { .. })) => {
                    let Model::Accessor { get, set, enumerable, configurable } = accessor else { unreachable!() };
                    let (e, c) = (enumerable, configurable);
                    assert_eq!((pair, attributes), ((get, set), flags(false, e, c).with(ACCESSOR)));
                }
                (found, model) => panic!("round {round}: {key:?} is {found:?}, the model says {model:?}"),
            }
        };
        check(key, match key.as_index() {
            Some(index) => indexed.get(&index).copied(),
            None => named.iter().find(|(k, _)| *k == key).map(|&(_, model)| model),
        });
        if round % 8 == 0 {
            let order = indexed.keys().map(|&i| index(i));
            let order = order.chain(named.iter().map(|(k, _)| *k).filter(|k| !k.is_symbol()));
            let order: Vec<_> = order.chain(named.iter().map(|(k, _)| *k).filter(|k| k.is_symbol())).collect();
            assert_eq!(objects.own_property_keys(&inner, o), order, "round {round}");
            for &key in &keys {
                check(key, match key.as_index() {
                    Some(index) => indexed.get(&index).copied(),
                    None => named.iter().find(|(k, _)| *k == key).map(|&(_, model)| model),
                });
            }
        }
    }
    if !cfg!(miri) {
        let enough = accepted > 8_000 && refused > 4_000 && asked > 20 && deleted > 300;
        assert!(enough, "{accepted} accepted, {refused} refused, {asked} asked, {deleted} deleted");
    }
}
