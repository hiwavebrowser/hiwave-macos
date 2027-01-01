//! The shape table's rules. Run with `cargo test -p sg-object`.

use sg_object::{Added, Attributes, PropertyKey, ProtoId, Root, ShapeId, ShapeTable, SlotIndex, MAX_PROPERTIES};
use std::collections::HashMap;

const PLAIN: Root = Root { proto: None, class: 0, inline_slots: 4 };
const DATA: Attributes = Attributes::DATA;
const READ_ONLY: Attributes = Attributes::DATA.without(Attributes::WRITABLE);

fn key(i: u32) -> PropertyKey {
    PropertyKey::string(i)
}

/// Of 14 keys the last three are symbols.
fn name(i: u32) -> PropertyKey {
    if i < 11 { key(i) } else { PropertyKey::symbol(i) }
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
        let k = name(random.below(14));
        let attributes = match random.below(4) {
            0 => READ_ONLY,
            1 => DATA.without(Attributes::ENUMERABLE),
            _ => DATA,
        };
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
        let mut shared = Vec::new();
        assert!(table.each_shared(*shape, |key, property| {
            assert_eq!(table.lookup(*shape, key), Some(property));
            shared.push((key, property.attributes));
            true
        }));
        assert_eq!(shared, listed);
        let named = listed.iter().filter(|(key, attributes)| !key.is_symbol() && attributes.contains(Attributes::ENUMERABLE));
        assert_eq!(table.listed_count(*shape), Some(named.count() as u32));
        for i in 0..14 {
            let want = model.properties.iter().position(|p| p.0 == name(i));
            let slot = |i: usize| if i < 4 { SlotIndex::inline(i as u8) } else { SlotIndex::overflow(i as u32 - 4) };
            assert_eq!(table.lookup(*shape, name(i)).map(|p| p.slot), want.map(slot));
        }
    }
    assert!(swept > 1_000 && table.len() < 5_000, "{swept} freed, {} left", table.len());
}

#[test]
fn a_dictionary_is_not_listed_as_a_shared_shape_is() {
    let mut table = ShapeTable::new();
    let root = table.root(PLAIN);
    let shape = grow(&mut table, root, [1, 2]);
    let own = table.to_dictionary(shape);
    assert_eq!((table.listed_count(shape), table.listed_count(own)), (Some(2), None));
    assert!(!table.each_shared(own, |_, _| panic!("a dictionary shows nothing")));
    let mut shown = 0;
    assert!(!table.each_shared(shape, |_, _| {
        shown += 1;
        false
    }));
    assert_eq!(shown, 1, "it stops when told to");
}
