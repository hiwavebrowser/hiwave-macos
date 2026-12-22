//! The shape table's rules. Run with `cargo test -p sg-object`.

use sg_object::{
    Added, Attributes, PropertyKey, ProtoId, Root, ShapeId, ShapeTable, SlotIndex, MAX_CHANGES, MAX_PROPERTIES,
};
use std::collections::HashMap;

const PLAIN: Root = Root { proto: None, class: 0, inline_slots: 4, reserved: 0 };
const DATA: Attributes = Attributes::DATA;
const READ_ONLY: Attributes = Attributes::DATA.without(Attributes::WRITABLE);

fn key(i: u32) -> PropertyKey {
    PropertyKey::string(i)
}

fn grow(table: &mut ShapeTable, mut shape: ShapeId, keys: impl IntoIterator<Item = u32>) -> ShapeId {
    for i in keys {
        shape = table.add(shape, key(i), DATA).unwrap().to;
    }
    shape
}

fn keys(table: &ShapeTable, shape: ShapeId) -> Vec<PropertyKey> {
    table.properties(shape).map(|(key, _)| key).collect()
}

#[test]
fn keys_of_different_sorts_never_collide() {
    let index = PropertyKey::index(7).unwrap();
    assert!(key(7) != index && key(7) != PropertyKey::symbol(7) && index != PropertyKey::symbol(7));
    assert_eq!((index.as_index(), key(7).as_index(), PropertyKey::symbol(7).as_index()), (Some(7), None, None));
    assert!(PropertyKey::symbol(7).is_symbol() && !key(7).is_symbol() && !index.is_symbol());
    assert_eq!(PropertyKey::index(u32::MAX), None);
    assert_eq!(PropertyKey::index(u32::MAX - 1).unwrap().as_index(), Some(u32::MAX - 1));
}

#[test]
fn objects_built_the_same_way_share_a_shape() {
    let mut table = ShapeTable::new();
    let root = table.root(PLAIN);
    assert_eq!(table.root(PLAIN), root);
    let a = grow(&mut table, root, [1, 2, 3]);
    assert_eq!(grow(&mut table, root, [1, 2, 3]), a);
    assert_ne!(grow(&mut table, root, [2, 1, 3]), a, "the order is part of it");
    for other in [
        Root { proto: Some(ProtoId(5)), ..PLAIN },
        Root { class: 1, ..PLAIN },
        Root { inline_slots: 5, ..PLAIN },
    ] {
        assert_ne!(table.root(other), root, "{other:?}");
    }
    let read_only = table.add(root, key(1), READ_ONLY).unwrap().to;
    assert_ne!(read_only, table.add(root, key(1), DATA).unwrap().to, "and so are the attributes");
}

#[test]
fn slots_fill_the_object_first_and_then_its_overflow() {
    let mut table = ShapeTable::new();
    let mut shape = table.root(Root { inline_slots: 2, ..PLAIN });
    let mut grew = Vec::new();
    for i in 0..20 {
        let Added { to, slot, grows } = table.add(shape, key(i), DATA).unwrap();
        let want = if i < 2 { SlotIndex::inline(i as u8) } else { SlotIndex::overflow(i - 2) };
        assert_eq!((slot, table.lookup(to, key(i)).unwrap().slot), (want, want));
        if grows {
            grew.push((i - 2, table.overflow_capacity(to)));
        }
        shape = to;
    }
    assert_eq!(grew, [(0, 4), (4, 8), (8, 16), (16, 32)]);
    assert_eq!((SlotIndex::inline(9).as_inline(), SlotIndex::inline(9).as_overflow()), (Some(9), None));
    assert_eq!((SlotIndex::overflow(9).as_inline(), SlotIndex::overflow(9).as_overflow()), (None, Some(9)));
}

#[test]
fn a_shape_does_not_see_what_its_descendants_added() {
    let mut table = ShapeTable::new();
    let root = table.root(PLAIN);
    // Few keys and many keys are looked up in different ways.
    for n in [3, 40] {
        let parent = grow(&mut table, root, 0..n);
        let long = grow(&mut table, parent, [100, 101]);
        let branch = grow(&mut table, parent, [101, 102]);
        assert_eq!(table.lookup(parent, key(100)), None);
        assert_eq!(table.lookup(branch, key(100)), None);
        assert_eq!(table.lookup(long, key(102)), None);
        let slot = |shape, k| table.lookup(shape, key(k)).unwrap().slot;
        assert_ne!(slot(long, 101), slot(branch, 101));
        assert_eq!(slot(long, 1), slot(branch, 1));
        assert_eq!(keys(&table, parent), (0..n).map(key).collect::<Vec<_>>());
        assert_eq!(keys(&table, branch), (0..n).chain([101, 102]).map(key).collect::<Vec<_>>());
    }
}

#[test]
fn changing_attributes_keeps_the_slot_and_the_order() {
    let mut table = ShapeTable::new();
    let root = table.root(PLAIN);
    let before = grow(&mut table, root, [1, 2, 3]);
    let after = table.reconfigure(before, key(2), READ_ONLY);
    assert_ne!(after, before);
    assert_eq!(table.reconfigure(before, key(2), READ_ONLY), after);
    assert_eq!(table.reconfigure(before, key(2), DATA), before, "no change, same shape");
    let (old, new) = (table.lookup(before, key(2)).unwrap(), table.lookup(after, key(2)).unwrap());
    assert_eq!((old.slot, old.attributes, new.slot, new.attributes), (new.slot, DATA, old.slot, READ_ONLY));
    assert_eq!(keys(&table, after), keys(&table, before));
}

#[test]
fn a_new_prototype_or_a_ban_on_new_keys_is_a_new_shape_with_the_same_properties() {
    let mut table = ShapeTable::new();
    let root = table.root(PLAIN);
    let before = grow(&mut table, root, [1, 2]);
    let moved = table.set_proto(before, Some(ProtoId(3)));
    let closed = table.prevent_extensions(before);
    assert!(before != moved && before != closed && moved != closed);
    assert_eq!((table.proto(before), table.proto(moved), table.proto(closed)), (None, Some(ProtoId(3)), None));
    assert_eq!([before, moved, closed].map(|s| table.is_extensible(s)), [true, true, false]);
    for shape in [moved, closed] {
        assert_eq!(table.lookup(shape, key(2)), table.lookup(before, key(2)));
    }
    assert_eq!(table.set_proto(before, None), before);
    assert_eq!(table.prevent_extensions(closed), closed);
    // Both can go on from the same place without seeing each other's keys.
    let (a, b) = (grow(&mut table, before, [7]), grow(&mut table, moved, [8]));
    assert!(table.lookup(a, key(8)).is_none() && table.lookup(b, key(7)).is_none());
    assert_eq!((table.proto(b), table.class(b)), (Some(ProtoId(3)), 0));
}

#[test]
fn only_the_newest_key_can_be_deleted_without_a_dictionary() {
    let mut table = ShapeTable::new();
    let root = table.root(PLAIN);
    let two = grow(&mut table, root, [1, 2]);
    let three = grow(&mut table, two, [3]);
    assert_eq!(table.remove(three, key(3)), Some(two));
    assert_eq!(table.remove(three, key(1)), None);
    let read_only = table.reconfigure(three, key(3), READ_ONLY);
    assert_eq!(table.remove(read_only, key(3)), None, "the step back undoes the change of attributes only");
}

#[test]
fn an_object_with_too_many_keys_must_become_a_dictionary() {
    let mut table = ShapeTable::new();
    let root = table.root(PLAIN);
    let full = grow(&mut table, root, 0..MAX_PROPERTIES);
    assert_eq!(table.add(full, key(MAX_PROPERTIES), DATA), None);
    assert_eq!(table.property_count(full), MAX_PROPERTIES);
}

#[test]
fn a_sweep_frees_shapes_no_object_needs() {
    let mut table = ShapeTable::new();
    let root = table.root(PLAIN);
    let kept = grow(&mut table, root, [1, 2]);
    let middle = grow(&mut table, root, [1]);
    let dead = grow(&mut table, middle, [5, 6]);
    let dead_parent = grow(&mut table, middle, [5]);
    let lonely = table.root(Root { class: 9, ..PLAIN });
    let mut freed = table.sweep(|shape| shape == kept);
    freed.sort();
    let mut want = vec![dead, dead_parent, lonely];
    want.sort();
    assert_eq!(freed, want, "the ancestors of a live shape stay");
    assert_eq!(table.len(), 3);
    // The transition to a freed shape is gone: this makes a new one, and may use a freed id.
    let again = grow(&mut table, middle, [5, 6]);
    assert_eq!(keys(&table, again), [1, 5, 6].map(key));
    assert_eq!(table.root(Root { class: 9, ..PLAIN }), table.root(Root { class: 9, ..PLAIN }));
    assert_eq!(table.len(), 6, "freed ids are used again");
    assert_eq!(keys(&table, kept), [1, 2].map(key));
}

#[test]
fn misuse_panics() {
    let mut table = ShapeTable::new();
    let root = table.root(PLAIN);
    let one = grow(&mut table, root, [1]);
    let closed = table.prevent_extensions(one);
    let mut panics = |f: &mut dyn FnMut(&mut ShapeTable)| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut table))).is_err()
    };
    assert!(panics(&mut |t| _ = t.add(one, key(1), DATA)), "a key it has");
    assert!(panics(&mut |t| _ = t.add(closed, key(2), DATA)), "a key on a shape that is closed");
    assert!(panics(&mut |t| _ = t.add(one, PropertyKey::index(0).unwrap(), DATA)), "an array index");
    assert!(panics(&mut |t| _ = t.reconfigure(one, key(2), DATA)), "a key it does not have");
    assert!(panics(&mut |t| _ = t.remove(one, key(2))), "a key it does not have");
    // `WRITABLE` says nothing of an accessor, so no property is both.
    let both = Attributes::ACCESSOR.with(Attributes::WRITABLE);
    assert!(panics(&mut |t| _ = t.add(one, key(2), both)), "a writable accessor");
    assert!(panics(&mut |t| _ = t.reconfigure(one, key(1), both)), "a writable accessor");
    let own = table.to_dictionary(one);
    let mut panics = |f: &mut dyn FnMut(&mut ShapeTable)| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut table))).is_err()
    };
    assert!(panics(&mut |t| _ = t.add(own, key(2), both)), "a writable accessor in a dictionary");
    assert!(panics(&mut |t| _ = t.reconfigure(own, key(1), both)), "a writable accessor in a dictionary");
}

/// One object that changes an attribute back and forth, or its prototype, would otherwise get a new shape each
/// time, each with its own copy of the keys, and a sweep frees none of them: each is an ancestor of the live one.
#[test]
fn steps_that_are_not_additions_end_in_a_dictionary() {
    type Turn = fn(&mut ShapeTable, ShapeId, u32) -> ShapeId;
    let turns: [(&str, Turn); 4] = [
        ("attributes", |t, shape, turn| t.reconfigure(shape, key(5), [READ_ONLY, DATA][turn as usize % 2])),
        ("prototypes", |t, shape, turn| t.set_proto(shape, Some(ProtoId(1 + turn % 2)))),
        ("both", |t, shape, turn| match turn % 3 {
            0 => t.reconfigure(shape, key(turn % 100), [READ_ONLY, DATA][turn as usize / 300 % 2]),
            1 => t.set_proto(shape, Some(ProtoId(turn))),
            _ => t.prevent_extensions(shape),
        }),
        ("sealing", |t, shape, turn| match turn % 2 {
            0 => t.reconfigure(shape, key(5), Attributes::WRITABLE),
            _ => t.set_integrity(shape, turn % 4 == 1),
        }),
    ];
    for (what, turn) in turns {
        let mut table = ShapeTable::new();
        let root = table.root(PLAIN);
        let full = grow(&mut table, root, 0..100);
        let (before, slots) = (table.len(), properties(&table, full));
        let mut shape = full;
        for n in 0..10_000 {
            let was = (table.is_dictionary(shape), shape);
            shape = turn(&mut table, shape, n);
            // Once a dictionary, it is changed in place.
            assert!(!was.0 || shape == was.1, "{what}");
        }
        assert!(table.is_dictionary(shape), "{what}");
        assert!(table.len() <= before + MAX_CHANGES as usize + 1, "{what}: {} shapes from {before}", table.len());
        // Every property is where it was, and the shape the object started from is as it was.
        let now = properties(&table, shape);
        assert!(now.iter().zip(&slots).all(|(now, was)| (now.0, now.1) == (was.0, was.1)), "{what}");
        assert_eq!((properties(&table, full), table.is_dictionary(full)), (slots, false), "{what}");
        // With only the dictionary alive, a sweep frees everything else that the turns made.
        table.sweep(|id| id == shape);
        assert_eq!(table.len(), 1, "{what}");
    }
}

/// The steps before the limit are shared like any others: objects that change the same way have one shape.
#[test]
fn up_to_the_limit_changes_are_shared_and_additions_do_not_count() {
    let mut table = ShapeTable::new();
    let root = table.root(PLAIN);
    let walk = |table: &mut ShapeTable| {
        let mut shape = grow(table, root, 0..4);
        for n in 0..MAX_CHANGES {
            shape = table.reconfigure(shape, key(n % 4), [READ_ONLY, DATA][(n / 4 % 2) as usize]);
            // An addition after every change: 32 changes and 36 additions.
            shape = table.add(shape, key(100 + n), DATA).unwrap().to;
        }
        shape
    };
    let (a, b) = (walk(&mut table), walk(&mut table));
    assert!(a == b && !table.is_dictionary(a));
    // More keys are still more shapes of the same line, shared.
    let (longer, again) = (grow(&mut table, a, [500, 501]), grow(&mut table, b, [500, 501]));
    assert!(longer == again && !table.is_dictionary(longer));
    // The next change gives each object a dictionary of its own.
    let (own, other) = (table.set_proto(longer, Some(ProtoId(9))), table.set_proto(again, Some(ProtoId(9))));
    assert!(own != other && table.is_dictionary(own) && table.is_dictionary(other));
    assert_eq!((table.proto(own), table.proto(longer)), (Some(ProtoId(9)), None));
    // Whichever change it is, and the change is made there.
    let read_only = table.reconfigure(longer, key(500), READ_ONLY);
    assert!(table.is_dictionary(read_only) && table.lookup(read_only, key(500)).unwrap().attributes == READ_ONLY);
    let closed = table.prevent_extensions(longer);
    assert!(table.is_dictionary(closed) && !table.is_extensible(closed) && !table.has_integrity(closed, false));
    let (sealed, frozen) = (table.set_integrity(longer, false), table.set_integrity(longer, true));
    assert!(table.is_dictionary(sealed) && table.has_integrity(sealed, false) && !table.has_integrity(sealed, true));
    assert!(table.is_dictionary(frozen) && table.has_integrity(frozen, true));
    assert!(table.is_extensible(longer) && table.lookup(longer, key(500)).unwrap().attributes == DATA);
    // A change that changes nothing is no step, at the limit as before it.
    assert_eq!(table.set_proto(longer, None), longer);
    assert_eq!(table.reconfigure(longer, key(500), DATA), longer);
}

/// What an object really has, kept beside its shape.
#[derive(Clone, Debug, PartialEq)]
struct Model {
    proto: Option<ProtoId>,
    extensible: bool,
    properties: Vec<(PropertyKey, Attributes)>,
}

struct Random(u32);

impl Random {
    fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 % n
    }
}

/// Random operations on a few objects, with sweeps in between. After each one the shape must agree with the model,
/// and two objects with one shape must be the same in every way: that is what a cache relies on.
#[test]
fn equal_shapes_mean_equal_objects() {
    let mut table = ShapeTable::new();
    let mut random = Random(7);
    let empty = Model { proto: None, extensible: true, properties: Vec::new() };
    let mut objects = vec![(table.root(PLAIN), empty.clone()); 12];
    let mut swept = 0;
    for _ in 0..30_000 {
        let at = random.below(12) as usize;
        let (mut shape, mut model) = objects[at].clone();
        let k = key(random.below(14));
        let attributes = if random.below(4) == 0 { READ_ONLY } else { DATA };
        let has = model.properties.iter().position(|p| p.0 == k);
        match (random.below(40), has) {
            (0, _) => (shape, model) = (table.root(PLAIN), empty.clone()),
            (1, _) => {
                model.proto = [None, Some(ProtoId(1)), Some(ProtoId(2))][random.below(3) as usize];
                shape = table.set_proto(shape, model.proto);
            }
            (2, _) => {
                model.extensible = false;
                shape = table.prevent_extensions(shape);
            }
            (3..=9, Some(i)) => match table.remove(shape, k) {
                Some(to) => {
                    assert_eq!(i, model.properties.len() - 1);
                    model.properties.pop();
                    shape = to;
                }
                None => (shape, model) = (table.root(PLAIN), empty.clone()),
            },
            (_, Some(i)) => {
                model.properties[i].1 = attributes;
                shape = table.reconfigure(shape, k, attributes);
            }
            (_, None) if model.extensible => {
                model.properties.push((k, attributes));
                shape = table.add(shape, k, attributes).unwrap().to;
            }
            _ => {}
        }
        objects[at] = (shape, model);
        if random.below(200) == 0 {
            swept += table.sweep(|id| objects.iter().any(|o| o.0 == id)).len();
        }
        let mut seen: HashMap<ShapeId, &Model> = HashMap::new();
        for (shape, model) in &objects {
            assert_eq!(*seen.entry(*shape).or_insert(model), model, "one shape, two different objects");
        }
        let (shape, model) = &objects[at];
        assert_eq!((table.proto(*shape), table.is_extensible(*shape)), (model.proto, model.extensible));
        let listed: Vec<_> = table.properties(*shape).map(|(key, p)| (key, p.attributes)).collect();
        assert_eq!(listed, model.properties);
        for i in 0..14 {
            let want = model.properties.iter().position(|p| p.0 == key(i));
            let slot = |i: usize| if i < 4 { SlotIndex::inline(i as u8) } else { SlotIndex::overflow(i as u32 - 4) };
            assert_eq!(table.lookup(*shape, key(i)).map(|p| p.slot), want.map(slot));
        }
    }
    assert!(swept > 1_000 && table.len() < 5_000, "{swept} freed, {} left", table.len());
}

fn properties(table: &ShapeTable, shape: ShapeId) -> Vec<(PropertyKey, SlotIndex, Attributes)> {
    table.properties(shape).map(|(key, property)| (key, property.slot, property.attributes)).collect()
}

#[test]
fn a_dictionary_starts_as_a_copy_that_one_object_owns() {
    let mut table = ShapeTable::new();
    let root = table.root(Root { proto: Some(ProtoId(4)), class: 3, inline_slots: 2, reserved: 0 });
    let shape = grow(&mut table, root, [5, 6, 7, 8]);
    let shape = table.reconfigure(shape, key(6), READ_ONLY);
    let shape = table.prevent_extensions(shape);
    let (a, b) = (table.to_dictionary(shape), table.to_dictionary(shape));
    assert!(a != shape && b != shape && a != b, "one each");
    assert!(table.is_dictionary(a) && !table.is_dictionary(shape));
    assert_eq!(table.to_dictionary(a), a);
    assert_eq!(properties(&table, a), properties(&table, shape));
    assert_eq!((table.proto(a), table.class(a), table.is_extensible(a)), (Some(ProtoId(4)), 3, false));
    assert_eq!((table.property_count(a), table.overflow_capacity(a)), (4, 4));
    assert_eq!(table.lookup(a, key(6)), table.lookup(shape, key(6)));
    assert_eq!(table.lookup(a, key(9)), None);
}

#[test]
fn a_dictionary_changes_in_place_and_its_slots_stay_where_they_are() {
    let mut table = ShapeTable::new();
    let root = table.root(Root { inline_slots: 2, ..PLAIN });
    let shape = grow(&mut table, root, [1, 2, 3, 4]);
    let (dictionary, other) = (table.to_dictionary(shape), table.to_dictionary(shape));
    let slot = |table: &ShapeTable, k| table.lookup(dictionary, key(k)).map(|property| property.slot);
    assert_eq!(table.remove(dictionary, key(2)), Some(dictionary));
    assert_eq!(keys(&table, dictionary), [key(1), key(3), key(4)]);
    let slots = [SlotIndex::inline(0), SlotIndex::overflow(0), SlotIndex::overflow(1)];
    assert_eq!([1, 3, 4].map(|k| slot(&table, k).unwrap()), slots);
    // The next key takes the slot that was freed, and comes last in the order.
    let added = table.add(dictionary, key(9), READ_ONLY).unwrap();
    assert_eq!(added, Added { to: dictionary, slot: SlotIndex::inline(1), grows: false });
    assert_eq!(keys(&table, dictionary), [key(1), key(3), key(4), key(9)]);
    assert_eq!(table.lookup(dictionary, key(9)).unwrap().attributes, READ_ONLY);
    assert_eq!(table.reconfigure(dictionary, key(3), READ_ONLY), dictionary);
    assert_eq!(table.lookup(dictionary, key(3)).unwrap().attributes, READ_ONLY);
    assert_eq!(slot(&table, 3), Some(SlotIndex::overflow(0)));
    assert_eq!(table.set_proto(dictionary, Some(ProtoId(2))), dictionary);
    assert_eq!(table.prevent_extensions(dictionary), dictionary);
    assert_eq!((table.proto(dictionary), table.is_extensible(dictionary)), (Some(ProtoId(2)), false));
    // Nothing else saw any of it.
    for untouched in [shape, other] {
        assert_eq!(keys(&table, untouched), [key(1), key(2), key(3), key(4)]);
        assert_eq!((table.proto(untouched), table.is_extensible(untouched)), (None, true));
        assert_eq!(table.lookup(untouched, key(3)).unwrap().attributes, DATA);
    }
}

#[test]
fn a_dictionary_has_no_limit_and_its_array_never_shrinks() {
    let mut table = ShapeTable::new();
    let root = table.root(PLAIN);
    let full = grow(&mut table, root, 0..MAX_PROPERTIES);
    let dictionary = table.to_dictionary(full);
    let before = table.len();
    let mut grew = Vec::new();
    for k in MAX_PROPERTIES..3000 {
        let added = table.add(dictionary, key(k), DATA).unwrap();
        assert_eq!((added.to, added.slot), (dictionary, SlotIndex::overflow(k - 4)));
        if added.grows {
            grew.push((k, table.overflow_capacity(dictionary)));
        }
    }
    assert_eq!(grew, [(1028, 2048), (2052, 4096)]);
    assert_eq!((table.len(), table.property_count(dictionary)), (before, 3000));
    for k in 0..2990 {
        assert_eq!(table.remove(dictionary, key(k)), Some(dictionary));
    }
    assert_eq!((table.property_count(dictionary), table.overflow_capacity(dictionary)), (10, 4096));
    assert_eq!(keys(&table, dictionary), (2990..3000).map(key).collect::<Vec<_>>());
    assert_eq!(table.lookup(dictionary, key(2995)).unwrap().slot, SlotIndex::overflow(2991));
    assert_eq!(table.lookup(dictionary, key(5)), None);
}

#[test]
fn a_sweep_frees_a_dead_dictionary_and_keeps_the_root_it_was_copied_from() {
    let mut table = ShapeTable::new();
    let root = table.root(PLAIN);
    let one = grow(&mut table, root, [1]);
    let two = grow(&mut table, one, [2]);
    let (dead, live) = (table.to_dictionary(root), table.to_dictionary(two));
    table.add(live, key(3), DATA).unwrap();
    // The live dictionary needs nothing but itself: the shapes it was copied from can go.
    let mut freed = table.sweep(|id| id == live || id == root);
    freed.sort();
    let mut expected = vec![one, two, dead];
    expected.sort();
    assert_eq!(freed, expected);
    assert_eq!(keys(&table, live), [key(1), key(2), key(3)]);
    // The dead dictionary had the root's description, and the root is still the root.
    assert_eq!((table.root(PLAIN), table.len()), (root, 2));
    assert_eq!(table.sweep(|_| false).len(), 2);
}

/// Random work on one dictionary against a list: order, attributes, and a slot that is a key's own from the time it
/// is added until it is deleted.
#[test]
fn a_dictionary_matches_a_model() {
    let mut table = ShapeTable::new();
    let root = table.root(Root { inline_slots: 3, ..PLAIN });
    let dictionary = table.to_dictionary(root);
    let mut model: Vec<(PropertyKey, SlotIndex, Attributes)> = Vec::new();
    let mut random = Random(7);
    let mut most = 0;
    for round in 0..30_000 {
        // Mostly adding for a while, then mostly deleting, so the list grows long and empties again.
        let adding = if round / 3000 % 2 == 0 { 7 } else { 3 };
        let k = key(random.below(400));
        let place = model.iter().position(|entry| entry.0 == k);
        match (random.below(10), place) {
            (n, None) if n < adding => {
                let attributes = if random.below(2) == 0 { DATA } else { READ_ONLY };
                let added = table.add(dictionary, k, attributes).unwrap();
                assert!(model.iter().all(|entry| entry.1 != added.slot), "round {round}: the slot is in use");
                model.push((k, added.slot, attributes));
            }
            (n, Some(place)) if n >= adding => {
                assert_eq!(table.remove(dictionary, k), Some(dictionary));
                model.remove(place);
            }
            (_, Some(place)) => {
                let attributes = if model[place].2 == DATA { READ_ONLY } else { DATA };
                assert_eq!(table.reconfigure(dictionary, k, attributes), dictionary);
                model[place].2 = attributes;
            }
            _ => {}
        }
        most = most.max(model.len());
        assert_eq!(table.property_count(dictionary) as usize, model.len());
        let found = table.lookup(dictionary, k).map(|property| (property.slot, property.attributes));
        assert_eq!(found, model.iter().find(|entry| entry.0 == k).map(|entry| (entry.1, entry.2)));
        if round % 97 == 0 {
            assert_eq!(properties(&table, dictionary), model, "round {round}");
            // Slots are reused, so the array is never asked to be longer than the most keys there were at once.
            assert!(table.overflow_capacity(dictionary) as usize <= most.next_power_of_two().max(4));
        }
    }
    assert!(most > 200, "{most}");
}
