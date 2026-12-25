//! Dictionary mode (SG2 section 4) and private keys. Run with `cargo test -p sg-object`.

use sg_object::{Attributes, PropertyKey, ProtoId, Root, ShapeId, ShapeTable, SlotIndex, MAX_PROPERTIES};
use std::collections::HashSet;

const PLAIN: Root = Root { proto: None, class: 0, inline_slots: 4 };
const DATA: Attributes = Attributes::DATA;
const READ_ONLY: Attributes = Attributes::DATA.without(Attributes::WRITABLE);

fn key(i: u32) -> PropertyKey {
    PropertyKey::string(i)
}

fn built(table: &mut ShapeTable, count: u32) -> ShapeId {
    let mut shape = table.root(PLAIN);
    for i in 0..count {
        shape = table.add(shape, key(i), DATA).unwrap().to;
    }
    shape
}

fn properties(table: &ShapeTable, shape: ShapeId) -> Vec<(PropertyKey, SlotIndex, Attributes)> {
    table.properties(shape).map(|(key, property)| (key, property.slot, property.attributes)).collect()
}

#[test]
fn a_private_key_is_its_own_sort() {
    let private = PropertyKey::private(7);
    assert!(private != key(7) && private != PropertyKey::symbol(7) && Some(private) != PropertyKey::index(7));
    assert!(private.is_private() && !private.is_symbol() && private.as_index().is_none());
    assert!(
        !key(7).is_private() && !PropertyKey::symbol(7).is_private() && !PropertyKey::index(7).unwrap().is_private()
    );
}

#[test]
fn a_dictionary_keeps_every_property_where_it_was() {
    let mut table = ShapeTable::new();
    let shared = built(&mut table, 6);
    let own = table.to_dictionary(shared);
    assert!(own != shared && table.is_dictionary(own) && !table.is_dictionary(shared));
    assert_eq!(properties(&table, own), properties(&table, shared));
    assert_eq!((table.property_count(own), table.overflow_capacity(own)), (6, table.overflow_capacity(shared)));
    assert_eq!(table.to_dictionary(own), own, "it is one already");
    let other = table.to_dictionary(shared);
    assert!(other != own, "one object's alone");
    // What is done to one is done to nothing else.
    assert_eq!(table.remove(own, key(1)), Some(own));
    assert_eq!((table.property_count(own), table.property_count(other), table.property_count(shared)), (5, 6, 6));
    assert_eq!(table.lookup(own, key(1)), None);
    assert!(table.lookup(shared, key(1)).is_some() && table.lookup(other, key(1)).is_some());
}

#[test]
fn a_freed_slot_is_used_again_and_the_new_key_is_listed_last() {
    let mut table = ShapeTable::new();
    let shared = built(&mut table, 6);
    let own = table.to_dictionary(shared);
    let freed = table.lookup(own, key(2)).unwrap().slot;
    table.remove(own, key(2));
    let added = table.add(own, key(9), DATA).unwrap();
    assert_eq!((added.to, added.slot, added.grows), (own, freed, false));
    let listed: Vec<PropertyKey> = table.properties(own).map(|(key, _)| key).collect();
    assert_eq!(listed, [0, 1, 3, 4, 5, 9].map(key));
}

#[test]
fn a_dictionary_changes_in_place() {
    let mut table = ShapeTable::new();
    let shared = built(&mut table, 3);
    let own = table.to_dictionary(shared);
    let slot = table.lookup(own, key(1)).unwrap().slot;
    assert_eq!(table.reconfigure(own, key(1), READ_ONLY), own);
    assert_eq!(table.lookup(own, key(1)).map(|p| (p.slot, p.attributes)), Some((slot, READ_ONLY)));
    assert_eq!(table.set_proto(own, Some(ProtoId(3))), own);
    assert_eq!(table.prevent_extensions(own), own);
    assert_eq!((table.proto(own), table.is_extensible(own)), (Some(ProtoId(3)), false));
    assert_eq!((table.proto(shared), table.is_extensible(shared)), (None, true));
    assert_eq!(table.lookup(shared, key(1)).map(|p| p.attributes), Some(DATA));
}

#[test]
fn a_dictionary_holds_more_than_a_shape_can_and_array_indices_too() {
    let mut table = ShapeTable::new();
    let shared = built(&mut table, MAX_PROPERTIES);
    assert_eq!(table.add(shared, key(MAX_PROPERTIES), DATA), None);
    let own = table.to_dictionary(shared);
    let added = table.add(own, key(MAX_PROPERTIES), DATA).unwrap();
    assert_eq!(added.slot, SlotIndex::overflow(MAX_PROPERTIES - 4));
    let index = PropertyKey::index(4_000_000_000).unwrap();
    table.add(own, index, READ_ONLY).unwrap();
    assert_eq!(table.lookup(own, index).map(|p| p.attributes), Some(READ_ONLY));
    assert_eq!(table.property_count(own), MAX_PROPERTIES + 2);
}

#[test]
fn a_sweep_frees_a_dead_dictionary_and_leaves_the_roots() {
    let mut table = ShapeTable::new();
    let root = table.root(PLAIN);
    let shared = built(&mut table, 2);
    let (dead, live) = (table.to_dictionary(root), table.to_dictionary(shared));
    let swept = table.sweep(|id| id == live || id == shared);
    assert_eq!(swept, [dead]);
    assert_eq!(table.root(PLAIN), root, "the dictionary made from the root did not take its place with it");
    assert_eq!(table.property_count(live), 2);
}

/// A dictionary against the plainest thing that could be right: a list in insertion order.
#[test]
fn random_adds_removes_and_changes_match_a_list() {
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut random = |n: u32| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % u64::from(n)) as u32
    };
    let mut table = ShapeTable::new();
    let root = table.root(PLAIN);
    let own = table.to_dictionary(root);
    let mut list: Vec<(PropertyKey, SlotIndex, Attributes)> = Vec::new();
    let mut capacity = 0;
    for step in 0..20_000 {
        let k = key(random(200));
        let at = list.iter().position(|entry| entry.0 == k);
        match at {
            None => {
                let added = table.add(own, k, DATA).unwrap();
                assert!(list.iter().all(|entry| entry.1 != added.slot), "step {step}: the slot is in use");
                let now = table.overflow_capacity(own);
                assert_eq!(added.grows, now != capacity, "step {step}");
                assert!(added.slot.as_overflow().is_none_or(|place| place < now), "step {step}");
                capacity = now;
                list.push((k, added.slot, DATA));
            }
            Some(at) if random(2) == 0 => {
                table.remove(own, k);
                list.remove(at);
            }
            Some(at) => {
                table.reconfigure(own, k, READ_ONLY);
                list[at].2 = READ_ONLY;
            }
        }
        assert_eq!(table.property_count(own) as usize, list.len());
        if step % 97 == 0 {
            assert_eq!(properties(&table, own), list);
            assert_eq!(list.iter().map(|entry| entry.1).collect::<HashSet<_>>().len(), list.len());
        }
    }
    // Slots are used again, so there are never more than the most keys held at once.
    assert!(capacity <= 256, "{capacity}");
}

/// Chrome 148 lets a class add `#x` to an object after `Object.preventExtensions` and after `Object.freeze`.
#[test]
fn a_private_key_is_added_to_a_shared_shape_that_takes_no_new_keys() {
    let mut table = ShapeTable::new();
    let shared = built(&mut table, 2);
    let closed = table.prevent_extensions(shared);
    let private = PropertyKey::private(1);
    let added = table.add(closed, private, DATA).unwrap();
    assert!(!table.is_extensible(added.to), "it still takes no other key");
    assert_eq!(table.lookup(added.to, private).map(|p| p.slot), Some(added.slot));
}

#[test]
fn a_private_key_is_added_to_a_dictionary_that_takes_no_new_keys() {
    let mut table = ShapeTable::new();
    let shared = built(&mut table, 2);
    let own = table.to_dictionary(shared);
    table.prevent_extensions(own);
    let private = PropertyKey::private(1);
    assert_eq!(table.add(own, private, DATA).map(|added| added.to), Some(own));
    assert!(table.lookup(own, private).is_some() && !table.is_extensible(own));
}
