//! Objects on the heap (SG2 section 3): inline and overflow slots, packed and holey elements, accessors and
//! dictionaries, with a collection before every allocation. Run with `cargo test -p sg-object`.

use sg_heap::{Config, Heap, Local, Scope};
use sg_object::{object, Attributes, Elements, PropertyKey, Root, ShapeTable};
use sg_value::Value;

const ROOT: Root = Root { proto: None, class: 0, inline_slots: 4 };
const DATA: Attributes = Attributes::DATA;
const HIDDEN: Attributes = Attributes::DATA.without(Attributes::ENUMERABLE);

fn stressed() -> Heap<Value> {
    Heap::new(Config { nursery_bytes: 4096, stress: 1, ..Config::default() })
}

/// A heap object that holds `n`: a value that is lost or left behind by a collection if nothing traces it.
fn marker<'s>(scope: &'s Scope<Value>, n: i32) -> Local<'s> {
    let local = scope.alloc(9, 1).unwrap();
    scope.store_immediate(local, 0, Value::int32(n));
    local
}

/// The number in a marker, or `None` for anything else.
fn number(scope: &Scope<Value>, value: Value) -> Option<i32> {
    let local = scope.checked(value)?;
    (value.is_heap_pointer() && scope.kind(local) == 9).then(|| scope.peek(local, 0).as_int32()).flatten()
}

fn name(n: u32) -> PropertyKey {
    PropertyKey::string(n)
}

fn index(n: u32) -> PropertyKey {
    PropertyKey::index(n).unwrap()
}

#[test]
fn properties_past_the_inline_slots_survive_collections() {
    let heap = stressed();
    let scope = heap.scope();
    let mut shapes = ShapeTable::new();
    let root = shapes.root(ROOT);
    let object = object::new(&scope, root, &shapes, 1).unwrap();
    object::set_extra(&scope, &shapes, object, 0, marker(&scope, 100));
    for i in 0..40 {
        let inner = scope.child();
        let value = marker(&inner, i);
        object::define_data(&inner, &mut shapes, object, name(i as u32), DATA, value).unwrap();
    }
    heap.collect();
    for i in 0..40 {
        let own = object::get(&scope, &shapes, object, name(i as u32)).unwrap();
        assert_eq!((own.attributes, number(&scope, own.value)), (DATA, Some(i)));
    }
    assert_eq!(number(&scope, object::extra(&scope, &shapes, object, 0)), Some(100), "the caller's slot");
}

#[test]
fn elements_are_packed_until_there_is_a_hole_and_far_ones_go_to_the_dictionary() {
    let heap = stressed();
    let scope = heap.scope();
    let mut shapes = ShapeTable::new();
    let root = shapes.root(ROOT);
    let object = object::new(&scope, root, &shapes, 0).unwrap();
    let define = |shapes: &mut ShapeTable, i: u32| {
        let inner = scope.child();
        let value = marker(&inner, i as i32);
        object::define_data(&inner, shapes, object, index(i), DATA, value).unwrap();
    };
    (0..20).for_each(|i| define(&mut shapes, i));
    assert_eq!(object::elements(&scope, object), Elements::Packed);
    object::remove(&scope, &mut shapes, object, index(19));
    assert_eq!(object::elements(&scope, object), Elements::Packed, "the last one leaves no hole");
    object::remove(&scope, &mut shapes, object, index(3));
    assert_eq!(object::elements(&scope, object), Elements::Holey);
    assert!(object::get(&scope, &shapes, object, index(3)).is_none());
    assert!(!shapes.is_dictionary(object::shape(&scope, object)), "elements are not in the shape");
    define(&mut shapes, 4_000_000);
    assert!(shapes.is_dictionary(object::shape(&scope, object)));
    heap.collect();
    let mut keys = Vec::new();
    object::own_keys(&scope, &shapes, object, &mut keys);
    let expected: Vec<PropertyKey> = (0..19).filter(|&i| i != 3).chain([4_000_000]).map(index).collect();
    assert_eq!(keys, expected);
    let own = object::get(&scope, &shapes, object, index(4_000_000)).unwrap();
    assert_eq!(number(&scope, own.value), Some(4_000_000));
}

#[test]
fn an_accessor_keeps_both_functions_and_can_become_data_again() {
    let heap = stressed();
    let scope = heap.scope();
    let mut shapes = ShapeTable::new();
    let root = shapes.root(ROOT);
    let object = object::new(&scope, root, &shapes, 0).unwrap();
    let accessor = Attributes::CONFIGURABLE.with(Attributes::ACCESSOR);
    for key in [name(1), index(2)] {
        let (getter, setter) = (marker(&scope, 1), marker(&scope, 2));
        object::define_accessor(&scope, &mut shapes, object, key, accessor, getter, setter).unwrap();
        heap.collect();
        let own = object::get(&scope, &shapes, object, key).unwrap();
        let got = (own.attributes, number(&scope, own.value), number(&scope, own.setter));
        assert_eq!(got, (accessor, Some(1), Some(2)));
        object::define_data(&scope, &mut shapes, object, key, DATA, marker(&scope, 3)).unwrap();
        let own = object::get(&scope, &shapes, object, key).unwrap();
        assert_eq!((own.attributes, number(&scope, own.value), own.setter), (DATA, Some(3), Value::undefined()));
    }
}

/// What the object should hold: index properties apart, the others in the order they were added.
#[derive(Default)]
struct Reference {
    indices: std::collections::BTreeMap<u32, Held>,
    named: Vec<(PropertyKey, Held)>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Held {
    attributes: Attributes,
    value: i32,
    setter: Option<i32>,
}

impl Reference {
    fn get(&self, key: PropertyKey) -> Option<Held> {
        match key.as_index() {
            Some(i) => self.indices.get(&i).copied(),
            None => self.named.iter().find(|entry| entry.0 == key).map(|entry| entry.1),
        }
    }

    fn set(&mut self, key: PropertyKey, held: Held) {
        match key.as_index() {
            Some(i) => _ = self.indices.insert(i, held),
            None => match self.named.iter_mut().find(|entry| entry.0 == key) {
                Some(entry) => entry.1 = held,
                None => self.named.push((key, held)),
            },
        }
    }

    fn remove(&mut self, key: PropertyKey) {
        match key.as_index() {
            Some(i) => _ = self.indices.remove(&i),
            None => self.named.retain(|entry| entry.0 != key),
        }
    }

    fn keys(&self) -> Vec<PropertyKey> {
        let indices = self.indices.keys().map(|&i| index(i));
        let strings = self.named.iter().map(|e| e.0).filter(|k| !k.is_symbol() && !k.is_private());
        let symbols = self.named.iter().map(|e| e.0).filter(|k| k.is_symbol());
        indices.chain(strings).chain(symbols).collect()
    }
}

fn read(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, key: PropertyKey) -> Option<Held> {
    let own = object::get(scope, shapes, object, key)?;
    let accessor = own.attributes.contains(Attributes::ACCESSOR);
    Some(Held {
        attributes: own.attributes,
        value: number(scope, own.value).expect("a marker"),
        setter: accessor.then(|| number(scope, own.setter).expect("a marker")),
    })
}

/// xorshift64: the same steps every run.
struct Random(u64);

impl Random {
    fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % u64::from(n)) as u32
    }

    fn key(&mut self) -> PropertyKey {
        match self.below(10) {
            0..=3 => index(self.below(30)),
            4 => index(5_000 + self.below(3)),
            5..=7 => name(self.below(12)),
            8 => PropertyKey::symbol(self.below(3)),
            _ => PropertyKey::private(self.below(2)),
        }
    }
}

#[test]
fn random_changes_to_three_objects_match_a_reference() {
    let rounds: u32 = if cfg!(miri) { 100 } else { 4_000 };
    for seed in 1..=4u64 {
        let heap = stressed();
        let scope = heap.scope();
        let mut shapes = ShapeTable::new();
        let root = shapes.root(ROOT);
        let objects: Vec<Local> = (0..3).map(|_| object::new(&scope, root, &shapes, 0).unwrap()).collect();
        let mut references: [Reference; 3] = Default::default();
        let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        // Steps that ended on a shared shape with an overflow array, on a dictionary, and with holey elements.
        let (mut shared, mut dictionaries, mut holey) = (0, 0, 0);
        for step in 0..rounds {
            let inner = scope.child();
            let which = random.below(3) as usize;
            // A new object now and then: one that has become a dictionary stays one.
            if random.below(40) == 0 {
                let fresh = object::new(&inner, root, &shapes, 0).unwrap();
                inner.assign(objects[which], fresh);
                references[which] = Reference::default();
            }
            let (object, reference) = (objects[which], &mut references[which]);
            let mut key = random.key();
            let mut operation = random.below(8);
            // The first object is kept from what makes a dictionary (a far index, a delete, an index that is not an
            // assignment's), so that shared shapes get as long a run as dictionaries do.
            if which == 0 {
                if key.as_index().is_some_and(|i| i >= 30) {
                    key = name(random.below(12));
                }
                if matches!(operation, 4 | 5) || (operation == 3 && key.as_index().is_some()) {
                    operation = 0;
                }
            }
            let n = step as i32;
            match operation {
                0..=2 => {
                    let plain = key.is_private() || (which == 0 && key.as_index().is_some());
                    let attributes = if !plain && random.below(5) == 0 { HIDDEN } else { DATA };
                    let value = marker(&inner, n);
                    object::define_data(&inner, &mut shapes, object, key, attributes, value).unwrap();
                    reference.set(key, Held { attributes, value: n, setter: None });
                }
                3 if !key.is_private() => {
                    let attributes = Attributes::CONFIGURABLE.with(Attributes::ACCESSOR);
                    let (getter, setter) = (marker(&inner, n), marker(&inner, -n));
                    object::define_accessor(&inner, &mut shapes, object, key, attributes, getter, setter).unwrap();
                    reference.set(key, Held { attributes, value: n, setter: Some(-n) });
                }
                4 | 5 => {
                    object::remove(&inner, &mut shapes, object, key);
                    reference.remove(key);
                }
                _ => {
                    if let Some(held) = reference.get(key).filter(|held| held.setter.is_none()) {
                        let value = marker(&inner, n);
                        object::put(&inner, &shapes, object, key, value);
                        reference.set(key, Held { value: n, ..held });
                    }
                }
            }
            assert_eq!(read(&inner, &shapes, object, key), reference.get(key), "seed {seed} step {step} {key:?}");
            let id = object::shape(&inner, object);
            dictionaries += u32::from(shapes.is_dictionary(id));
            shared += u32::from(!shapes.is_dictionary(id) && shapes.overflow_capacity(id) > 0);
            holey += u32::from(object::elements(&inner, object) == Elements::Holey);
            if step % 50 == 0 {
                for (object, reference) in objects.iter().zip(&references) {
                    let mut keys = Vec::new();
                    object::own_keys(&inner, &shapes, *object, &mut keys);
                    assert_eq!(keys, reference.keys(), "seed {seed} step {step}");
                    for key in keys {
                        assert_eq!(read(&inner, &shapes, *object, key), reference.get(key), "seed {seed} step {step}");
                    }
                }
            }
        }
        let floor = rounds / 20;
        assert!(shared > floor && dictionaries > floor && holey > floor, "{shared} {dictionaries} {holey}");
    }
}

/// What `Object.freeze` does: no new keys, then every element redefined.
#[test]
fn an_element_of_an_object_that_takes_no_new_keys_can_be_redefined() {
    let heap = stressed();
    let scope = heap.scope();
    let mut shapes = ShapeTable::new();
    let root = shapes.root(ROOT);
    let object = object::new(&scope, root, &shapes, 0).unwrap();
    for i in 0..4 {
        let value = marker(&scope, i);
        object::define_data(&scope, &mut shapes, object, index(i as u32), DATA, value).unwrap();
    }
    let closed = shapes.prevent_extensions(object::shape(&scope, object));
    object::set_shape(&scope, object, closed);
    let frozen = Attributes::ENUMERABLE;
    for i in 0..3 {
        object::define_data(&scope, &mut shapes, object, index(i as u32), frozen, marker(&scope, i + 10)).unwrap();
        let own = object::get(&scope, &shapes, object, index(i as u32)).unwrap();
        assert_eq!((own.attributes, number(&scope, own.value)), (frozen, Some(i + 10)));
    }
    let accessor = Attributes::ENUMERABLE.with(Attributes::ACCESSOR);
    let (getter, setter) = (marker(&scope, 1), marker(&scope, 2));
    object::define_accessor(&scope, &mut shapes, object, index(3), accessor, getter, setter).unwrap();
    assert_eq!(object::get(&scope, &shapes, object, index(3)).unwrap().attributes, accessor);
    assert!(!shapes.is_extensible(object::shape(&scope, object)), "it still takes no new key");
    let mut keys = Vec::new();
    object::own_keys(&scope, &shapes, object, &mut keys);
    assert_eq!(keys, [0, 1, 2, 3].map(index));
}

/// A new shape for every key whose attributes change would copy the key list every time, and the last shape would
/// keep them all: 1,000 keys frozen held 51 MB. A large object becomes a dictionary instead.
#[test]
fn a_large_object_frozen_key_by_key_makes_few_shapes() {
    let heap: Heap<Value> = Heap::new(Config::default());
    let scope = heap.scope();
    let mut shapes = ShapeTable::new();
    let root = shapes.root(Root { proto: None, class: 0, inline_slots: 4 });
    let object = object::new(&scope, root, &shapes, 0).unwrap();
    let value = scope.immediate(Value::int32(1));
    let keys: Vec<PropertyKey> = (0..1000).map(PropertyKey::string).collect();
    for &key in &keys {
        object::define_data(&scope, &mut shapes, object, key, Attributes::DATA, value).unwrap();
    }
    let before = shapes.len();
    for &key in &keys {
        object::define_data(&scope, &mut shapes, object, key, Attributes::ENUMERABLE, value).unwrap();
    }
    assert!(shapes.len() <= before + 1, "{} shapes became {}", before, shapes.len());
    for &key in &keys {
        assert_eq!(object::get(&scope, &shapes, object, key).unwrap().attributes, Attributes::ENUMERABLE);
    }
}

/// Indices each the longest step past the last would make an array of holes that only grows.
#[test]
fn indices_far_apart_are_not_kept_as_elements() {
    let heap: Heap<Value> = Heap::new(Config::default());
    let scope = heap.scope();
    let mut shapes = ShapeTable::new();
    let root = shapes.root(Root { proto: None, class: 0, inline_slots: 4 });
    let object = object::new(&scope, root, &shapes, 0).unwrap();
    let value = scope.immediate(Value::int32(1));
    for i in 0..2000u32 {
        let key = PropertyKey::index(i * 1024).unwrap();
        object::define_data(&scope, &mut shapes, object, key, Attributes::DATA, value).unwrap();
    }
    assert!(shapes.is_dictionary(object::shape(&scope, object)));
    let allocated = heap.counters().allocated_bytes;
    assert!(allocated < 1 << 20, "{allocated} bytes for 2,000 properties");
}

#[test]
fn an_index_refused_as_an_element_again_and_again_stays_quick() {
    let heap: Heap<Value> = Heap::new(Config::default());
    let scope = heap.scope();
    let mut shapes = ShapeTable::new();
    let root = shapes.root(ROOT);
    let object = object::new(&scope, root, &shapes, 0).unwrap();
    let inner = scope.child();
    let one = inner.immediate(Value::int32(1));
    for i in 0..131_000 {
        object::define_data(&inner, &mut shapes, object, index(i), DATA, one).unwrap();
    }
    for i in 0..130_999 {
        object::remove(&inner, &mut shapes, object, index(i));
    }
    // Just past what the elements array holds, with one element left in it.
    let clock = std::time::Instant::now();
    for _ in 0..2_000 {
        object::define_data(&inner, &mut shapes, object, index(131_500), DATA, one).unwrap();
        object::remove(&inner, &mut shapes, object, index(131_500));
        // Far above a healthy run (milliseconds), far below one that reads every element each time.
        assert!(clock.elapsed().as_secs() < 5, "too slow");
    }
    assert!(object::get(&inner, &shapes, object, index(130_999)).is_some());
}
