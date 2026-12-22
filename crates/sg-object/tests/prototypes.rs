//! Prototype chains: where a lookup finds a property, and when a cache may trust what it remembered.
//! Run with `cargo test -p sg-object`.

use sg_heap::{Config, Heap, Local, Scope};
use sg_object::{
    Attributes, Deleted, Found, Lookup, Objects, PropertyKey, ProtoId, Root, SlotIndex, StoreLookup, ValidityCell,
};
use sg_value::Value;

const DATA: Attributes = Attributes::DATA;
const READ_ONLY: Attributes = Attributes::DATA.without(Attributes::WRITABLE);
const ACCESSOR: Attributes = Attributes::ACCESSOR.with(Attributes::CONFIGURABLE);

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

fn define(objects: &Objects, scope: &Scope<Value>, object: Local, k: u32, value: u32, attributes: Attributes) {
    let value = scope.immediate(int(value));
    objects.define_own(scope, object, key(k), attributes, value).unwrap();
}

/// An object with two inline slots, this prototype and these data properties.
fn make<'s>(objects: &Objects, scope: &'s Scope<Value>, proto: Option<Local>, values: &[(u32, u32)]) -> Local<'s> {
    let proto = proto.map(|proto| objects.as_prototype(scope, proto));
    let object = objects.create(scope, Root { proto, class: 0, inline_slots: 2, reserved: 0 }).unwrap();
    values.iter().for_each(|&(k, value)| define(objects, scope, object, k, value, DATA));
    object
}

/// The number a full lookup finds, whether it is data or the slot of an accessor.
fn read(objects: &Objects, scope: &Scope<Value>, object: Local, k: u32) -> Option<i32> {
    let scope = scope.child();
    match objects.get(&scope, object, key(k)) {
        Found::Data(value) | Found::Accessor(value) => scope.get(value).as_int32(),
        Found::Absent => None,
    }
}

fn cell_of(lookup: Lookup) -> ValidityCell {
    match lookup {
        Lookup::Proto { cell, .. } => cell,
        Lookup::Absent { cell: Some(cell) } | Lookup::Getter { cell: Some(cell), .. } => cell,
        other => panic!("no cell in {other:?}"),
    }
}

/// top {1: 100, 2: 200 as an accessor} <- middle {3: 300} <- near {4: 400} <- receiver {5: 500}
struct Chain<'s> {
    top: Local<'s>,
    middle: Local<'s>,
    near: Local<'s>,
    receiver: Local<'s>,
    ids: [ProtoId; 3],
}

fn chain<'s>(objects: &Objects, scope: &'s Scope<Value>) -> Chain<'s> {
    let top = make(objects, scope, None, &[(1, 100)]);
    define(objects, scope, top, 2, 200, ACCESSOR);
    let middle = make(objects, scope, Some(top), &[(3, 300)]);
    let near = make(objects, scope, Some(middle), &[(4, 400)]);
    let receiver = make(objects, scope, Some(near), &[(5, 500)]);
    let ids = [top, middle, near].map(|object| objects.as_prototype(scope, object));
    Chain { top, middle, near, receiver, ids }
}

#[test]
fn an_object_that_becomes_a_prototype_keeps_what_it_has() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let base = make(&objects, &scope, None, &[(1, 10), (2, 20), (3, 30)]);
    assert_eq!(objects.prototypes(), 0);
    let id = objects.as_prototype(&scope, base);
    assert_eq!((objects.as_prototype(&scope, base), objects.prototypes()), (id, 1));
    assert!(objects.shapes().is_dictionary(objects.shape(&scope, base)));
    assert_eq!([1, 2, 3, 4].map(|k| read(&objects, &scope, base, k)), [Some(10), Some(20), Some(30), None]);
    let child = make(&objects, &scope, Some(base), &[]);
    assert_eq!(objects.shapes().proto(objects.shape(&scope, child)), Some(id));
    assert!(scope.is_same(objects.prototype_of(&scope, child).unwrap(), base));
    assert!(scope.is_same(objects.holder(&scope, id), base));
    assert!(objects.prototype_of(&scope, base).is_none());
    let other = make(&objects, &scope, None, &[]);
    assert_ne!(objects.as_prototype(&scope, other), id);
}

#[test]
fn a_lookup_says_where_a_property_is_read_from() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let Chain { top, receiver, ids: [top_id, middle_id, near_id], .. } = chain(&objects, &scope);
    assert_eq!(objects.lookup_get(&scope, receiver, key(5)), Lookup::Own { slot: SlotIndex::inline(0) });
    let cell = cell_of(objects.lookup_get(&scope, receiver, key(4)));
    assert!(objects.is_valid(cell));
    let slot = SlotIndex::inline(0);
    for (k, holder, value) in [(4, near_id, 400), (3, middle_id, 300), (1, top_id, 100)] {
        assert_eq!(objects.lookup_get(&scope, receiver, key(k)), Lookup::Proto { holder, slot, cell }, "key {k}");
        assert_eq!(scope.get(objects.load_from(&scope, holder, slot)), int(value));
    }
    let getter = Lookup::Getter { holder: Some(top_id), slot: SlotIndex::inline(1), cell: Some(cell) };
    assert_eq!(objects.lookup_get(&scope, receiver, key(2)), getter);
    assert_eq!(objects.lookup_get(&scope, receiver, key(9)), Lookup::Absent { cell: Some(cell) });
    let found = [1, 2, 3, 4, 5, 9].map(|k| read(&objects, &scope, receiver, k));
    assert_eq!(found, [Some(100), Some(200), Some(300), Some(400), Some(500), None]);
    // Another object built the same way gets the same answers: that is what lets a cache keep them by shape.
    let twin = make(&objects, &scope, Some(objects.holder(&scope, near_id)), &[(5, 0)]);
    assert_eq!(objects.shape(&scope, twin), objects.shape(&scope, receiver));
    for k in [1, 2, 3, 4, 5, 9] {
        assert_eq!(objects.lookup_get(&scope, twin, key(k)), objects.lookup_get(&scope, receiver, key(k)));
    }
    // An own property hides an inherited one.
    define(&objects, &scope, receiver, 3, 33, DATA);
    assert_eq!(objects.lookup_get(&scope, receiver, key(3)), Lookup::Own { slot: SlotIndex::inline(1) });
    assert_eq!((read(&objects, &scope, receiver, 3), read(&objects, &scope, twin, 3)), (Some(33), Some(300)));
    // With no prototype there is nothing to watch.
    let alone = make(&objects, &scope, None, &[]);
    define(&objects, &scope, alone, 2, 7, ACCESSOR);
    assert_eq!(objects.lookup_get(&scope, alone, key(9)), Lookup::Absent { cell: None });
    let own = Lookup::Getter { holder: None, slot: SlotIndex::inline(0), cell: None };
    assert_eq!(objects.lookup_get(&scope, alone, key(2)), own);
    let _ = top;
}

fn delete(objects: &Objects, scope: &Scope<Value>, object: Local, k: u32) {
    assert_eq!(objects.delete_own(scope, object, key(k)), Deleted::Removed);
}

/// What is done to the chain, and whether the cell the receiver's lookups were given must die.
type Change = (&'static str, fn(&Objects, &Scope<Value>, &Chain), bool);

const CHANGES: [Change; 16] = [
    ("a key added to the nearest prototype", |o, s, c| define(o, s, c.near, 7, 1, DATA), true),
    ("a key added in the middle", |o, s, c| define(o, s, c.middle, 7, 1, DATA), true),
    ("a key added at the top", |o, s, c| define(o, s, c.top, 7, 1, DATA), true),
    ("the newest key deleted at the top", |o, s, c| delete(o, s, c.top, 2), true),
    ("an older key deleted at the top", |o, s, c| delete(o, s, c.top, 1), true),
    ("a key made read-only in the middle", |o, s, c| define(o, s, c.middle, 3, 300, READ_ONLY), true),
    ("the middle cut off from the top", |o, s, c| assert!(o.set_proto(s, c.middle, None)), true),
    ("the top given a prototype", |o, s, c| {
        let other = make(o, s, None, &[]);
        assert!(o.set_proto(s, c.top, Some(o.as_prototype(s, other))));
    }, true),
    ("a new value at the top", |o, s, c| define(o, s, c.top, 1, 101, DATA), false),
    ("a new value in the nearest prototype", |o, s, c| define(o, s, c.near, 4, 401, DATA), false),
    ("a key added to the receiver", |o, s, c| define(o, s, c.receiver, 7, 1, DATA), false),
    ("a key added to a prototype of something else", |o, s, _| {
        let other = make(o, s, None, &[]);
        make(o, s, Some(other), &[]);
        define(o, s, other, 7, 1, DATA);
    }, false),
    ("another object made from the nearest prototype", |o, s, c| _ = make(o, s, Some(c.near), &[(8, 8)]), false),
    ("the receiver made a prototype", |o, s, c| _ = make(o, s, Some(c.receiver), &[]), false),
    ("the top closed to new keys", |o, s, c| o.prevent_extensions(s, c.top), false),
    ("a collection", |o, s, _| _ = o.collect(s), false),
];

#[test]
fn a_cell_dies_when_its_chain_changes_and_only_then() {
    for (what, change, dies) in CHANGES {
        let (heap, objects) = (stressed(), Objects::new());
        let scope = heap.scope();
        let chain = chain(&objects, &scope);
        let before = [1, 2, 3, 4, 9].map(|k| objects.lookup_get(&scope, chain.receiver, key(k)));
        let cell = cell_of(before[0]);
        assert_eq!(objects.invalidations(), 0);
        change(&objects, &scope, &chain);
        assert_eq!((objects.is_valid(cell), objects.invalidations()), (!dies, u64::from(dies)), "{what}");
        let after = [1, 2, 3, 4, 9].map(|k| objects.lookup_get(&scope, chain.receiver, key(k)));
        if dies {
            // The next lookup is given a new cell. The dead one stays dead.
            let new = cell_of(after[4]);
            assert!(new != cell && objects.is_valid(new) && !objects.is_valid(cell), "{what}");
        } else if !objects.shapes().is_dictionary(objects.shape(&scope, chain.receiver)) {
            // (A receiver that became a prototype is answered with its own cell from then on.)
            assert_eq!(after, before, "{what}");
        }
    }
}

#[test]
fn a_dead_cell_is_how_a_cache_learns_of_a_key_that_now_hides_another() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let Chain { middle, near, receiver, ids: [top_id, middle_id, near_id], .. } = chain(&objects, &scope);
    let slot = SlotIndex::inline(0);
    let old = cell_of(objects.lookup_get(&scope, receiver, key(1)));
    assert_eq!(objects.lookup_get(&scope, receiver, key(1)), Lookup::Proto { holder: top_id, slot, cell: old });
    define(&objects, &scope, middle, 1, 111, DATA);
    let Lookup::Proto { holder, slot, cell } = objects.lookup_get(&scope, receiver, key(1)) else { panic!() };
    assert_eq!((holder, scope.get(objects.load_from(&scope, holder, slot))), (middle_id, int(111)));
    assert!(!objects.is_valid(old) && objects.is_valid(cell));
    // And of one that is gone.
    assert_eq!(objects.delete_own(&scope, near, key(4)), Deleted::Removed);
    assert!(!objects.is_valid(cell));
    assert!(matches!(objects.lookup_get(&scope, receiver, key(4)), Lookup::Absent { cell: Some(_) }));
    let _ = near_id;
}

#[test]
fn a_dictionary_proves_nothing_by_its_shape() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let Chain { near, receiver, ids: [top_id, _, near_id], .. } = chain(&objects, &scope);
    // An ordinary object in dictionary mode: nothing to keep, and the full lookup still works.
    define(&objects, &scope, receiver, 6, 600, DATA);
    assert_eq!(objects.delete_own(&scope, receiver, key(5)), Deleted::Removed);
    assert!(objects.shapes().is_dictionary(objects.shape(&scope, receiver)));
    for k in [1, 4, 5, 6, 9] {
        assert_eq!(objects.lookup_get(&scope, receiver, key(k)), Lookup::Uncacheable, "key {k}");
        assert_eq!(objects.lookup_set(&scope, receiver, key(k)), StoreLookup::Uncacheable, "key {k}");
    }
    let found = [1, 4, 5, 6, 9].map(|k| read(&objects, &scope, receiver, k));
    assert_eq!(found, [Some(100), Some(400), None, Some(600), None]);
    // A prototype read directly: its own cell stands for its keys, so it can be cached all the same.
    let own = objects.lookup_get(&scope, near, key(4));
    let cell = cell_of(own);
    assert_eq!(own, Lookup::Proto { holder: near_id, slot: SlotIndex::inline(0), cell });
    let inherited = Lookup::Proto { holder: top_id, slot: SlotIndex::inline(0), cell };
    assert_eq!(objects.lookup_get(&scope, near, key(1)), inherited);
    assert_eq!(objects.lookup_get(&scope, near, key(9)), Lookup::Absent { cell: Some(cell) });
    define(&objects, &scope, near, 9, 900, DATA);
    assert!(!objects.is_valid(cell));
    let Lookup::Proto { holder, slot, cell } = objects.lookup_get(&scope, near, key(9)) else { panic!() };
    assert_eq!((holder, scope.get(objects.load_from(&scope, holder, slot))), (near_id, int(900)));
    assert_eq!(objects.delete_own(&scope, near, key(4)), Deleted::Removed);
    assert!(!objects.is_valid(cell));
    assert_eq!(objects.lookup_set(&scope, near, key(9)), StoreLookup::Uncacheable);
}

#[test]
fn a_store_lookup_says_what_a_store_does() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let Chain { top, near, receiver, ids: [top_id, ..], .. } = chain(&objects, &scope);
    define(&objects, &scope, near, 6, 600, READ_ONLY);
    define(&objects, &scope, receiver, 7, 700, READ_ONLY);
    define(&objects, &scope, receiver, 8, 800, ACCESSOR);
    let cell = cell_of(objects.lookup_get(&scope, receiver, key(9)));
    assert_eq!(objects.lookup_set(&scope, receiver, key(5)), StoreLookup::Own { slot: SlotIndex::inline(0) });
    assert_eq!(objects.lookup_set(&scope, receiver, key(7)), StoreLookup::Refused, "read-only");
    assert_eq!(objects.lookup_set(&scope, receiver, key(6)), StoreLookup::Refused, "read-only above");
    let own = StoreLookup::Setter { holder: None, slot: SlotIndex::overflow(0), cell: None };
    assert_eq!(objects.lookup_set(&scope, receiver, key(8)), own);
    let above = StoreLookup::Setter { holder: Some(top_id), slot: SlotIndex::inline(1), cell: Some(cell) };
    assert_eq!(objects.lookup_set(&scope, receiver, key(2)), above);
    // A key that is new to the object, whether or not a prototype has a writable one.
    let shape = objects.shape(&scope, receiver);
    for k in [9, 4] {
        let answer = objects.lookup_set(&scope, receiver, key(k));
        let StoreLookup::Add { to, slot, cell: Some(guard), grows } = answer else { panic!("key {k}: {answer:?}") };
        assert_eq!((slot, guard, grows), (SlotIndex::overflow(1), cell, false));
        assert_eq!(objects.shape(&scope, receiver), shape, "asking changes nothing");
        let twin = make(&objects, &scope, Some(near), &[(5, 0)]);
        define(&objects, &scope, twin, 7, 0, READ_ONLY);
        define(&objects, &scope, twin, 8, 0, ACCESSOR);
        assert_eq!(objects.shape(&scope, twin), shape);
        let value = scope.immediate(int(k * 11));
        objects.store_transition(&scope, twin, to, slot, value).unwrap();
        assert_eq!((objects.shape(&scope, twin), read(&objects, &scope, twin, k)), (to, Some(k as i32 * 11)));
        // The same as defining it the long way.
        define(&objects, &scope, receiver, k, 1, DATA);
        assert_eq!(objects.shape(&scope, receiver), to);
        assert_eq!(objects.delete_own(&scope, receiver, key(k)), Deleted::Removed);
    }
    // A setter that appears above kills the cell an `Add` was given.
    define(&objects, &scope, top, 9, 0, ACCESSOR);
    assert!(!objects.is_valid(cell));
    assert!(matches!(objects.lookup_set(&scope, receiver, key(9)), StoreLookup::Setter { holder: Some(_), .. }));
    objects.prevent_extensions(&scope, receiver);
    assert_eq!(objects.lookup_set(&scope, receiver, key(4)), StoreLookup::Refused, "no new keys");
    assert_eq!(objects.lookup_set(&scope, receiver, key(5)), StoreLookup::Own { slot: SlotIndex::inline(0) });
}

#[test]
fn a_store_that_adds_a_key_grows_the_array_when_it_must() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let object = make(&objects, &scope, None, &[(1, 1), (2, 2)]);
    let mut grew = Vec::new();
    for k in 3..12 {
        let StoreLookup::Add { to, slot, cell: None, grows } = objects.lookup_set(&scope, object, key(k)) else {
            panic!("key {k}")
        };
        let allocations = heap.counters().allocations;
        let value = scope.immediate(int(k));
        objects.store_transition(&scope, object, to, slot, value).unwrap();
        assert_eq!(heap.counters().allocations - allocations, u64::from(grows), "key {k}");
        grew.push(grows);
    }
    assert_eq!(grew, [true, false, false, false, true, false, false, false, true]);
    (1..12).for_each(|k| assert_eq!(read(&objects, &scope, object, k as u32), Some(k)));
}

#[test]
fn an_object_cannot_become_its_own_ancestor() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let Chain { top, middle, receiver, ids: [top_id, middle_id, near_id], .. } = chain(&objects, &scope);
    let cell = cell_of(objects.lookup_get(&scope, receiver, key(9)));
    for id in [top_id, middle_id, near_id] {
        assert!(!objects.set_proto(&scope, top, Some(id)), "{id:?}");
    }
    assert!(objects.prototype_of(&scope, top).is_none() && objects.is_valid(cell));
    assert!(!objects.set_proto(&scope, middle, Some(near_id)));
    assert!(scope.is_same(objects.prototype_of(&scope, middle).unwrap(), top));
    // The same prototype again is no change, and an object that is not a prototype cannot be in a cycle.
    assert!(objects.set_proto(&scope, middle, Some(top_id)) && objects.is_valid(cell));
    assert!(objects.set_proto(&scope, receiver, Some(top_id)));
    assert_eq!([1, 3, 4, 5].map(|k| read(&objects, &scope, receiver, k)), [Some(100), None, None, Some(500)]);
}

#[test]
fn a_prototype_lives_as_long_as_an_object_made_from_it() {
    let heap = Heap::new(Config { nursery_bytes: 4096, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let cell = {
        let outer = scope.child();
        let cell = {
            // Only the receiver's shape says that it needs `near`, and only `near`'s that it needs `top`.
            let receiver = outer.escapable().escape(|inner| {
                let top = make(&objects, inner, None, &[(1, 100)]);
                let near = make(&objects, inner, Some(top), &[(2, 200)]);
                make(&objects, inner, Some(near), &[(3, 300)])
            });
            for _ in 0..3 {
                objects.collect(&outer);
                assert_eq!(objects.prototypes(), 2);
                assert_eq!([1, 2, 3].map(|k| read(&objects, &outer, receiver, k)), [Some(100), Some(200), Some(300)]);
            }
            cell_of(objects.lookup_get(&outer, receiver, key(1)))
        };
        assert!(objects.is_valid(cell));
        cell
    };
    // The receiver is gone. The heap's own collections do not know what a prototype is, and keep them.
    heap.collect();
    assert_eq!((objects.prototypes(), heap.used_bytes()), (2, 96));
    let freed = objects.collect(&scope);
    heap.scavenge();
    assert_eq!((objects.prototypes(), heap.used_bytes()), (0, 0));
    assert!(!freed.is_empty() && !objects.is_valid(cell), "a cell of a dead prototype is dead");
    // The numbers are used again, and the old cell does not come back to life.
    let top = make(&objects, &scope, None, &[(1, 1)]);
    let receiver = make(&objects, &scope, Some(top), &[]);
    let new = cell_of(objects.lookup_get(&scope, receiver, key(1)));
    assert!(objects.is_valid(new) && !objects.is_valid(cell) && new != cell);
    assert_eq!(objects.prototypes(), 1);
}

#[test]
fn a_prototype_that_died_is_forgotten_by_the_one_above_it() {
    let heap = Heap::new(Config { nursery_bytes: 4096, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let top = make(&objects, &scope, None, &[(1, 100)]);
    let kept = make(&objects, &scope, Some(top), &[]);
    let receiver = make(&objects, &scope, Some(kept), &[]);
    {
        // A second prototype under `top`, and an object made from it, that nothing holds.
        let inner = scope.child();
        let dead = make(&objects, &inner, Some(top), &[]);
        make(&objects, &inner, Some(dead), &[]);
    }
    assert_eq!(objects.prototypes(), 3);
    objects.collect(&scope);
    assert_eq!(objects.prototypes(), 2);
    // Its number goes to a prototype that has nothing to do with `top`.
    let other = make(&objects, &scope, None, &[]);
    let below = make(&objects, &scope, Some(other), &[]);
    let (cell, apart) = [receiver, below].map(|object| cell_of(objects.lookup_get(&scope, object, key(9)))).into();
    // A change to `top` reaches what is below it now, and nothing else.
    define(&objects, &scope, top, 2, 200, DATA);
    assert!(!objects.is_valid(cell) && objects.is_valid(apart));
    assert_eq!(objects.invalidations(), 1);
}

/// Eight objects that are given properties and each other as prototypes at random. Every answer a lookup gave is
/// kept with the receiver's shape, as an inline cache keeps it, and on every round each kept answer that a cache
/// would still use (the shape is the same and the cell is valid) is checked against a plain model.
#[test]
fn what_a_cache_remembers_is_true_for_as_long_as_it_may_be_used() {
    const N: usize = 8;
    let heap = Heap::new(Config { nursery_bytes: 4096, stress: 11, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut random = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 33) as usize % below
    };
    // The first four are used as prototypes. The other four never are, and are replaced by new objects now and
    // then, or all of them would soon be dictionaries, which a cache keeps nothing about.
    let mut made: Vec<Local> = (0..N).map(|_| make(&objects, &scope, None, &[])).collect();
    let mut props: Vec<Vec<(u32, u32, Attributes)>> = vec![Vec::new(); N];
    let mut proto: [Option<usize>; N] = [None; N];
    let mut cache: Vec<(usize, sg_object::ShapeId, u32, Lookup)> = Vec::new();
    let (mut used, mut by_kind) = (0_u32, [0_u32; 5]);
    let rounds = if cfg!(miri) { 150 } else { 6000 };
    for round in 0..rounds {
        let (a, b, k) = (random(N), random(N / 2), random(6) as u32);
        if round % 40 == 0 {
            let fresh = N / 2 + random(N / 2);
            made[fresh] = make(&objects, &scope, None, &[]);
            (props[fresh], proto[fresh]) = (Vec::new(), None);
        }
        let place = props[a].iter().position(|entry| entry.0 == k);
        let inner = scope.child();
        match random(12) {
            0..=3 => {
                let (value, attributes) = (random(1000) as u32, [DATA, DATA, READ_ONLY, ACCESSOR][random(4)]);
                define(&objects, &inner, made[a], k, value, attributes);
                match place {
                    Some(place) => props[a][place] = (k, value, attributes),
                    None => props[a].push((k, value, attributes)),
                }
            }
            4..=5 => {
                let expected = if place.is_some() { Deleted::Removed } else { Deleted::Absent };
                assert_eq!(objects.delete_own(&inner, made[a], key(k)), expected);
                place.map(|place| props[a].remove(place));
            }
            6..=7 => {
                let target = (random(4) != 0).then_some(b);
                let mut above = target;
                let mut cycle = false;
                while let Some(at) = above {
                    cycle |= at == a;
                    above = proto[at];
                }
                let id = target.map(|target| objects.as_prototype(&inner, made[target]));
                assert_eq!(objects.set_proto(&inner, made[a], id), !cycle, "round {round}");
                if !cycle {
                    proto[a] = target;
                }
            }
            8..=9 => {
                // A store the way the interpreter does it: ask, then use the answer.
                let mut found = None;
                let mut at = Some(a);
                while let (Some(object), None) = (at, found) {
                    found = props[object].iter().find(|entry| entry.0 == k).map(|entry| (object, entry.2));
                    at = proto[object];
                }
                let answer = objects.lookup_set(&inner, made[a], key(k));
                let value = inner.immediate(int(round));
                let dictionary = objects.shapes().is_dictionary(objects.shape(&inner, made[a]));
                match (answer, found) {
                    (StoreLookup::Uncacheable, _) if dictionary => {}
                    (StoreLookup::Setter { holder, .. }, Some((at, attributes))) if !dictionary => {
                        assert!(attributes.contains(Attributes::ACCESSOR) && holder.is_none() == (at == a));
                    }
                    (StoreLookup::Refused, Some((_, attributes))) if !dictionary => {
                        assert_eq!(attributes, READ_ONLY);
                    }
                    (StoreLookup::Own { slot }, Some((at, attributes))) if !dictionary && at == a => {
                        assert_eq!(attributes, DATA);
                        objects.store(&inner, made[a], slot, value);
                        props[a][place.unwrap()].1 = round;
                    }
                    (StoreLookup::Add { to, slot, .. }, found) if !dictionary => {
                        assert!(found.is_none_or(|(at, attributes)| at != a && attributes == DATA));
                        objects.store_transition(&inner, made[a], to, slot, value).unwrap();
                        props[a].push((k, round, DATA));
                    }
                    other => panic!("round {round}: {other:?}"),
                }
            }
            10 if round % 20 == 0 => {
                // The ids that died will be used again: a cache has to forget them, as SG3 does.
                let freed = objects.collect(&inner);
                cache.retain(|entry| !freed.contains(&entry.1));
            }
            _ => {}
        }
        drop(inner);
        let naive = |receiver: usize, k: u32| {
            let mut at = Some(receiver);
            while let Some(object) = at {
                if let Some(entry) = props[object].iter().find(|entry| entry.0 == k) {
                    return Some((entry.1 as i32, entry.2.contains(Attributes::ACCESSOR)));
                }
                at = proto[object];
            }
            None
        };
        // A new lookup: the long way agrees with the model, and the answer is remembered.
        let (receiver, k) = (random(N), random(6) as u32);
        let object = made[receiver];
        assert_eq!(read(&objects, &scope, object, k), naive(receiver, k).map(|found| found.0), "round {round}");
        cache.push((receiver, objects.shape(&scope, object), k, objects.lookup_get(&scope, object, key(k))));
        if cache.len() > 400 {
            cache.swap_remove(random(400));
        }
        for &(receiver, shape, k, lookup) in &cache {
            let inner = scope.child();
            let object = made[receiver];
            if objects.shape(&inner, object) != shape {
                continue;
            }
            let live = |cell: Option<ValidityCell>| cell.is_none_or(|cell| objects.is_valid(cell));
            // What the cached answer says the property is: its value and whether it is an accessor.
            let (kind, said) = match lookup {
                Lookup::Own { slot } => (0, Some((objects.load(&inner, object, slot), false))),
                Lookup::Proto { holder, slot, cell } if live(Some(cell)) => {
                    (1, Some((objects.load_from(&inner, holder, slot), false)))
                }
                Lookup::Getter { holder: None, slot, .. } => (2, Some((objects.load(&inner, object, slot), true))),
                Lookup::Getter { holder: Some(holder), slot, cell } if live(cell) => {
                    (3, Some((objects.load_from(&inner, holder, slot), true)))
                }
                Lookup::Absent { cell } if live(cell) => (4, None),
                _ => continue,
            };
            let said = said.map(|(value, accessor)| (inner.get(value).as_int32().unwrap(), accessor));
            assert_eq!(said, naive(receiver, k), "round {round}: object {receiver} key {k} cached {lookup:?}");
            used += 1;
            by_kind[kind] += 1;
        }
    }
    if !cfg!(miri) {
        assert!(used > 20_000 && by_kind.iter().all(|&count| count > 200), "{used} {by_kind:?}");
    }
}
