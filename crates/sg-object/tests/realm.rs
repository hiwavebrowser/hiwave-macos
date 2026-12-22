//! The global object's cells, shapes for primitives, and slots an object keeps for itself.
//! Run with `cargo test -p sg-object`.

use sg_heap::{Config, Heap, Local, Scope};
use sg_object::{
    Attributes, Descriptor, GlobalState, Lookup, Objects, PropertyKey, Root, SlotIndex, Stored, KIND_FIRST_FREE,
    KIND_OBJECT, KIND_PAIR, KIND_STORE,
};
use sg_value::Value;
use std::collections::HashMap;

const PLAIN: Root = Root { proto: None, class: 0, inline_slots: 2, reserved: 0 };
const DATA: Attributes = Attributes::DATA;
const READ_ONLY: Attributes = Attributes::DATA.without(Attributes::WRITABLE);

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

fn put(objects: &Objects, scope: &Scope<Value>, object: Local, key: PropertyKey, attributes: Attributes, value: u32) {
    objects.define_own(scope, object, key, attributes, scope.immediate(int(value))).unwrap();
}

fn read(objects: &Objects, scope: &Scope<Value>, object: Local, slot: SlotIndex) -> Value {
    let scope = scope.child();
    scope.get(objects.load(&scope, object, slot))
}

#[test]
fn reserved_slots_are_the_objects_own_and_properties_start_after_them() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let function = Root { class: 3, inline_slots: 3, reserved: 2, ..PLAIN };
    let f = objects.create(&scope, function).unwrap();
    for i in 0..2 {
        objects.store(&scope, f, SlotIndex::inline(i), scope.immediate(int(100 + u32::from(i))));
    }
    // One property fits in the object after the two reserved slots; the next goes to the overflow array.
    let slots: Vec<SlotIndex> = (0..3)
        .map(|k| objects.define_own(&scope, f, name(k), DATA, scope.immediate(int(k))).unwrap().slot)
        .collect();
    assert_eq!(slots, [SlotIndex::inline(2), SlotIndex::overflow(0), SlotIndex::overflow(1)]);
    let shape = objects.shape(&scope, f);
    assert_eq!(objects.shapes().overflow_capacity(shape), 4);
    let own = |f| (0..2).map(|i| read(&objects, &scope, f, SlotIndex::inline(i))).collect::<Vec<_>>();
    assert_eq!(own(f), [int(100), int(101)]);
    assert_eq!(objects.own_keys(&scope, f).len(), 3);
    // A dictionary keeps them where they are too.
    assert!(objects.delete(&scope, f, name(0)));
    assert!(objects.shapes().is_dictionary(objects.shape(&scope, f)));
    (3..40).for_each(|k| put(&objects, &scope, f, name(k), DATA, k));
    assert_eq!(own(f), [int(100), int(101)]);
    for k in 1..40 {
        assert_eq!(objects.get_own(&scope, f, name(k)).map(|(value, _)| scope.get(value)), Some(int(k)));
    }
    // Another count of reserved slots is another shape, and an object without any is as before.
    let other = objects.create(&scope, Root { reserved: 1, ..function }).unwrap();
    assert_ne!(objects.shape(&scope, other), shape);
    let plain = objects.create(&scope, PLAIN).unwrap();
    let first = objects.define_own(&scope, plain, name(0), DATA, scope.immediate(int(0))).unwrap();
    assert_eq!(first.slot, SlotIndex::inline(0));
}

#[test]
#[should_panic(expected = "reserved")]
fn reserved_slots_have_to_be_in_the_object() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let _ = objects.create(&scope, Root { inline_slots: 1, reserved: 2, ..PLAIN });
}

#[test]
fn a_kind_of_the_embedders_is_left_alone() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    assert!([KIND_OBJECT, KIND_STORE, KIND_PAIR].iter().all(|&kind| kind < KIND_FIRST_FREE));
    assert_eq!(KIND_FIRST_FREE & sg_heap::OBJECT, sg_heap::OBJECT);
    // An environment: three slots and a shape word that means something else.
    let environment = scope.alloc(KIND_FIRST_FREE, 3).unwrap();
    scope.set_meta(environment, 0xFFFF_FFFF_FFFF);
    let object = objects.create(&scope, PLAIN).unwrap();
    scope.store(environment, 1, object);
    put(&objects, &scope, object, name(1), DATA, 5);
    assert_eq!(objects.collect(&scope), []);
    assert_eq!(scope.meta(environment), 0xFFFF_FFFF_FFFF);
    let held = scope.load(environment, 1);
    assert_eq!(objects.get_own(&scope, held, name(1)).map(|(value, _)| scope.get(value)), Some(int(5)));
}

#[test]
fn a_primitive_has_a_shape_that_caches_its_prototypes_methods() {
    let heap = Heap::new(Config { nursery_bytes: 4096, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let (string, number) = {
        let inner = scope.child();
        let top = objects.create(&inner, PLAIN).unwrap();
        put(&objects, &inner, top, name(9), DATA, 90);
        let proto = objects.create(&inner, Root { proto: Some(objects.as_prototype(&inner, top)), ..PLAIN }).unwrap();
        put(&objects, &inner, proto, name(1), DATA, 10);
        let pair = objects.pair(&inner, top, top).unwrap();
        objects.define_own(&inner, proto, name(2), Attributes::ACCESSOR, pair).unwrap();
        let string = objects.primitive_shape(&inner, proto, 5);
        assert_eq!(objects.primitive_shape(&inner, proto, 5), string);
        (string, objects.primitive_shape(&inner, top, 6))
    };
    assert_ne!(string, number);
    // Nothing holds the prototypes but the shapes, and no object has the shapes: both stay.
    let dead = objects.collect(&scope);
    assert!(!dead.is_empty() && !dead.contains(&string) && !dead.contains(&number));
    assert_eq!((objects.prototypes(), objects.shapes().property_count(string)), (2, 0));
    let Lookup::Proto { holder, slot, cell } = objects.lookup_get_from(string, name(1)) else { panic!("not found") };
    assert_eq!(scope.get(objects.load_from(&scope, holder, slot)), int(10));
    let Lookup::Proto { holder: above, slot, cell: same } = objects.lookup_get_from(string, name(9)) else { panic!() };
    assert_eq!((scope.get(objects.load_from(&scope, above, slot)), same), (int(90), cell));
    let from_number = objects.lookup_get_from(number, name(9));
    assert!(above != holder && matches!(from_number, Lookup::Proto { holder, .. } if holder == above));
    assert!(matches!(objects.lookup_get_from(string, name(2)), Lookup::Getter { holder: Some(h), .. } if h == holder));
    assert_eq!(objects.lookup_get_from(string, name(7)), Lookup::Absent { cell: Some(cell) });
    assert_eq!(objects.lookup_get_from(number, name(1)), Lookup::Absent { cell: Some(cell_of(&objects, number)) });
    assert_eq!(objects.lookup_get_from(string, PropertyKey::index(0).unwrap()), Lookup::Uncacheable);
    // A change to the prototype kills the cell, as for an object's.
    assert!(objects.is_valid(cell));
    let proto = objects.holder(&scope, holder);
    put(&objects, &scope, proto, name(7), DATA, 70);
    assert!(!objects.is_valid(cell));
    assert!(matches!(objects.lookup_get_from(string, name(7)), Lookup::Proto { holder: h, .. } if h == holder));
}

fn cell_of(objects: &Objects, shape: sg_object::ShapeId) -> sg_object::ValidityCell {
    match objects.lookup_get_from(shape, name(1_000)) {
        Lookup::Absent { cell: Some(cell) } => cell,
        other => panic!("{other:?}"),
    }
}

/// The state of a cell without its slot.
fn state(objects: &Objects, cell: sg_object::GlobalCell) -> &'static str {
    match objects.global_state(cell) {
        GlobalState::Missing => "missing",
        GlobalState::Mutable(_) => "mutable",
        GlobalState::Constant(_) => "constant",
        GlobalState::Accessor(_) => "accessor",
    }
}

fn global(objects: &Objects, scope: &Scope<Value>, cell: sg_object::GlobalCell) -> Option<Value> {
    let scope = scope.child();
    objects.load_global(&scope, cell).map(|value| scope.get(value))
}

#[test]
fn a_global_cell_follows_its_name_through_every_change() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    {
        let inner = scope.child();
        let object = objects.create(&inner, PLAIN).unwrap();
        put(&objects, &inner, object, name(1), DATA, 10);
        objects.set_global_object(&inner, object);
    }
    // Nothing else holds the global object.
    objects.collect(&scope);
    let g = objects.global_object(&scope);
    assert!(objects.shapes().is_dictionary(objects.shape(&scope, g)));
    let (x, y) = (objects.global_cell(name(1)), objects.global_cell(name(2)));
    assert_eq!((objects.global_cell(name(1)), objects.global_cell(name(2))), (x, y));
    assert_ne!(x, y);
    assert_eq!([state(&objects, x), state(&objects, y)], ["mutable", "missing"]);
    assert_eq!([global(&objects, &scope, x), global(&objects, &scope, y)], [Some(int(10)), None]);
    // A store through the cell, and one by name, are the same slot.
    let value = scope.immediate(int(11));
    assert!(objects.store_global(&scope, x, value) && !objects.store_global(&scope, y, value));
    assert_eq!(objects.get_own(&scope, g, name(1)).map(|(value, _)| scope.get(value)), Some(int(11)));
    assert!(matches!(objects.set(&scope, g, name(1), scope.immediate(int(12))).unwrap(), Stored::Done));
    assert_eq!((global(&objects, &scope, x), state(&objects, x)), (Some(int(12)), "mutable"));
    // The name appears, turns read-only, turns into an accessor, goes, and comes back.
    put(&objects, &scope, g, name(2), DATA, 20);
    assert_eq!((state(&objects, y), global(&objects, &scope, y)), ("mutable", Some(int(20))));
    put(&objects, &scope, g, name(2), READ_ONLY, 21);
    assert_eq!((state(&objects, y), global(&objects, &scope, y)), ("constant", Some(int(21))));
    assert!(!objects.store_global(&scope, y, value));
    assert_eq!(global(&objects, &scope, y), Some(int(21)));
    let getter = Descriptor { get: Some(g), ..Descriptor::default() };
    assert!(objects.define_property(&scope, g, name(2), getter, |_, _| false).unwrap());
    assert_eq!(state(&objects, y), "accessor");
    let pair = objects.load_global(&scope, y).unwrap();
    assert!(scope.is_same(objects.getter(&scope, pair), g) && !objects.store_global(&scope, y, value));
    assert!(objects.delete(&scope, g, name(2)));
    assert_eq!((state(&objects, y), global(&objects, &scope, y)), ("missing", None));
    put(&objects, &scope, g, name(3), DATA, 30);
    put(&objects, &scope, g, name(2), DATA, 22);
    assert_eq!((state(&objects, y), global(&objects, &scope, y)), ("mutable", Some(int(22))));
    assert_eq!(global(&objects, &scope, x), Some(int(12)));
    // The same name on another object is not the global.
    let other = objects.create(&scope, PLAIN).unwrap();
    put(&objects, &scope, other, name(2), READ_ONLY, 99);
    assert!(objects.delete(&scope, other, name(2)));
    assert_eq!((state(&objects, y), global(&objects, &scope, y)), ("mutable", Some(int(22))));
}

#[test]
#[should_panic(expected = "global object")]
fn a_realm_has_one_global_object() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    for _ in 0..2 {
        objects.set_global_object(&scope, objects.create(&scope, PLAIN).unwrap());
    }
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

/// 1,500 names come, change and go on the global object at random; each cell is held against a map.
#[test]
fn global_cells_agree_with_a_map_through_random_changes() {
    let stress = if cfg!(miri) { 1 } else { 11 };
    let heap = Heap::new(Config { nursery_bytes: 4096, stress, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    objects.set_global_object(&scope, objects.create(&scope.child(), PLAIN).unwrap());
    let (names, rounds) = if cfg!(miri) { (40, 300) } else { (1_500, 60_000) };
    let mut random = Random(0xD1B5_4A32_D192_ED03);
    // What the global has under each name: the value and whether it can be written.
    let mut model: HashMap<u32, (u32, bool)> = HashMap::new();
    let mut cells = HashMap::new();
    let mut seen = [0u32; 4];
    for round in 0..rounds {
        let inner = scope.child();
        let g = objects.global_object(&inner);
        let k = random.next(names);
        // Half of the names get their cell before they exist, the others when they are first looked at.
        if k.is_multiple_of(2) || random.next(4) == 0 {
            cells.entry(k).or_insert_with(|| objects.global_cell(name(k)));
        }
        match random.next(10) {
            0..=3 => {
                put(&objects, &inner, g, name(k), DATA, round);
                model.insert(k, (round, true));
            }
            4 => {
                put(&objects, &inner, g, name(k), READ_ONLY, round);
                model.insert(k, (round, false));
            }
            5..=6 => {
                let expected = model.get(&k).is_none_or(|&(_, writable)| writable);
                let stored = objects.set(&inner, g, name(k), inner.immediate(int(round))).unwrap();
                let done = matches!(stored, Stored::Done);
                assert_eq!(done, expected);
                if done {
                    model.insert(k, (round, true));
                }
            }
            7 => {
                if let Some(&cell) = cells.get(&k) {
                    let expected = model.get(&k).is_some_and(|&(_, writable)| writable);
                    assert_eq!(objects.store_global(&inner, cell, inner.immediate(int(round))), expected);
                    if expected {
                        model.insert(k, (round, true));
                    }
                }
            }
            _ => {
                assert!(objects.delete(&inner, g, name(k)));
                model.remove(&k);
            }
        }
        let check = |k: u32, cell| {
            let expected = model.get(&k).map(|&(value, _)| int(value));
            assert_eq!(global(&objects, &inner, cell), expected, "name {k}, round {round}");
            let by_name = objects.get_own(&inner, g, name(k)).map(|(value, _)| inner.get(value));
            assert_eq!(by_name, expected, "name {k}, round {round}");
            match (objects.global_state(cell), model.get(&k)) {
                (GlobalState::Missing, None) => 0,
                (GlobalState::Mutable(_), Some((_, true))) => 1,
                (GlobalState::Constant(_), Some((_, false))) => 2,
                (found, model) => panic!("name {k}, round {round}: {found:?} for {model:?}"),
            }
        };
        if let Some(&cell) = cells.get(&k) {
            seen[check(k, cell)] += 1;
        }
        if round % 2_000 == 0 {
            for (&k, &cell) in &cells {
                check(k, cell);
            }
            objects.collect(&inner);
        }
    }
    if !cfg!(miri) {
        assert!(seen[0] > 3_000 && seen[1] > 10_000 && seen[2] > 2_000, "{seen:?}");
        assert!(model.len() > 1_024, "the global never had more keys than a shape can: {}", model.len());
    }
}
