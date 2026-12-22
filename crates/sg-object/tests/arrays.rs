//! Arrays: objects whose `length` follows their elements. Run with `cargo test -p sg-object`.

use sg_heap::{Config, Heap, Local, Scope};
use sg_object::ElementsKind::*;
use sg_object::{
    Attributes, DefineError, Deleted, Descriptor, Found, Lookup, Objects, OwnProperty, PropertyKey, Root, SlotIndex,
    StoreLookup, Stored, CLASS_ARRAY,
};
use sg_value::Value;
use std::collections::BTreeMap;

const ARRAY: Root = Root { proto: None, class: CLASS_ARRAY, inline_slots: 2, reserved: 0 };
const PLAIN: Root = Root { class: 0, ..ARRAY };
const LENGTH: PropertyKey = PropertyKey::string(0);
const WRITABLE: Attributes = Attributes::WRITABLE;
const CONFIGURABLE: Attributes = Attributes::CONFIGURABLE;
const DATA: Attributes = Attributes::DATA;
const READ_ONLY: Attributes = Attributes::DATA.without(WRITABLE);
const UNDEFINED: Value = Value::undefined();
/// The size of a `PLAIN` object in the heap.
const OBJECT_BYTES: usize = 48;

/// A heap that collects every space before every allocation and poisons what it frees.
fn stressed() -> Heap<Value> {
    Heap::new(Config { nursery_bytes: 4096, stress: 1, ..Config::default() })
}

fn int(i: u32) -> Value {
    Value::int32(i as i32)
}

fn idx(index: u32) -> PropertyKey {
    PropertyKey::index(index).unwrap()
}

fn never(_: Local, _: Local) -> bool {
    false
}

fn array<'s>(objects: &Objects, scope: &'s Scope<Value>, length: u32) -> Local<'s> {
    objects.create_array(scope, ARRAY, LENGTH, length).unwrap()
}

fn len(objects: &Objects, scope: &Scope<Value>, array: Local) -> u32 {
    objects.array_length(scope, array)
}

fn at(objects: &Objects, scope: &Scope<Value>, object: Local, index: u32) -> Option<Value> {
    let scope = scope.child();
    match objects.get_index(&scope, object, index) {
        Found::Data(value) => Some(scope.get(value)),
        Found::Accessor(_) => panic!("element {index} is an accessor"),
        Found::Absent => None,
    }
}

/// `object[index] = value` the short way; whether that did it.
fn put(objects: &Objects, scope: &Scope<Value>, object: Local, index: u32, value: Value) -> bool {
    objects.set_index(scope, object, index, scope.immediate(value)).unwrap()
}

/// `object[index] = value` as the interpreter does it: the short way, and the long way if that declines.
fn assign(objects: &Objects, scope: &Scope<Value>, object: Local, index: u32, value: Value) -> bool {
    let scope = scope.child();
    let value = scope.immediate(value);
    objects.set_index(&scope, object, index, value).unwrap()
        || matches!(objects.set(&scope, object, idx(index), value).unwrap(), Stored::Done)
}

/// `array.length = value`: what `set` says.
fn assign_length(objects: &Objects, scope: &Scope<Value>, array: Local, value: Value) -> &'static str {
    let scope = scope.child();
    match objects.set(&scope, array, LENGTH, scope.immediate(value)).unwrap() {
        Stored::Done => "done",
        Stored::Refused => "refused",
        Stored::Length => "not a length",
        Stored::Setter(_) => "setter",
    }
}

fn define_length(objects: &Objects, scope: &Scope<Value>, array: Local, descriptor: Descriptor) -> bool {
    objects.define_property(scope, array, LENGTH, descriptor, never).unwrap()
}

fn length_is_writable(objects: &Objects, scope: &Scope<Value>, array: Local) -> bool {
    let scope = scope.child();
    let Some(OwnProperty::Data { attributes, .. }) = objects.get_own_property(&scope, array, LENGTH) else {
        panic!("an array's length is a data property")
    };
    assert!(!attributes.contains(Attributes::ENUMERABLE) && !attributes.contains(CONFIGURABLE));
    attributes.contains(WRITABLE)
}

fn indices(objects: &Objects, scope: &Scope<Value>, object: Local) -> Vec<u32> {
    objects.own_indices(scope, object).into_iter().map(|(index, _)| index).collect()
}

#[test]
fn an_array_has_a_length_that_reads_like_any_property() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let a = array(&objects, &scope, 0);
    let plain = objects.create(&scope, PLAIN).unwrap();
    assert!(objects.is_array(&scope, a) && !objects.is_array(&scope, plain));
    assert_eq!((len(&objects, &scope, a), objects.own_property_keys(&scope, a)), (0, vec![LENGTH]));
    let Some(OwnProperty::Data { value, attributes }) = objects.get_own_property(&scope, a, LENGTH) else { panic!() };
    assert_eq!((scope.get(value), attributes), (int(0), WRITABLE));
    // A read caches by shape as any property's does, and the slot is the first the object has.
    let slot = SlotIndex::inline(0);
    assert_eq!(objects.lookup_get(&scope, a, LENGTH), Lookup::Own { slot });
    (0..3).for_each(|i| assert!(put(&objects, &scope, a, i, int(i))));
    assert_eq!(scope.get(objects.load(&scope, a, slot)), int(3));
    assert_eq!(objects.own_property_keys(&scope, a), [idx(0), idx(1), idx(2), LENGTH]);
    // Every array of one root has one shape, and no other object has it.
    let b = objects.create_array(&scope, ARRAY, LENGTH, 7).unwrap();
    assert_eq!(objects.shape(&scope, a), objects.shape(&scope, b));
    assert_eq!((len(&objects, &scope, b), objects.elements_len(&scope, b), at(&objects, &scope, b, 3)), (7, 0, None));
    objects.define_own(&scope, plain, LENGTH, WRITABLE, scope.immediate(int(0))).unwrap();
    assert_ne!(objects.shape(&scope, plain), objects.shape(&scope, a));
    assert!(put(&objects, &scope, plain, 4, int(4)));
    assert_eq!(objects.get_own(&scope, plain, LENGTH).map(|(value, _)| scope.get(value)), Some(int(0)));
    // The length comes after the slots the object keeps for itself.
    let c = objects.create_array(&scope, Root { inline_slots: 3, reserved: 2, ..ARRAY }, LENGTH, 1).unwrap();
    assert_eq!(objects.lookup_get(&scope, c, LENGTH), Lookup::Own { slot: SlotIndex::inline(2) });
    assert!(put(&objects, &scope, c, 1, int(1)));
    assert_eq!((len(&objects, &scope, c), scope.get(objects.load(&scope, c, SlotIndex::inline(2)))), (2, int(2)));
}

#[test]
fn a_store_past_the_end_raises_the_length() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let a = array(&objects, &scope, 0);
    assert!(put(&objects, &scope, a, 5, int(5)));
    assert_eq!((len(&objects, &scope, a), objects.elements_kind(&scope, a)), (6, HoleyInt));
    // A hole that is filled is below the length.
    assert!(put(&objects, &scope, a, 2, int(2)));
    assert_eq!(len(&objects, &scope, a), 6);
    // The long way raises it too: an element that is not plain data, then one far away.
    objects.define_index(&scope, a, 10, READ_ONLY, scope.immediate(int(10))).unwrap();
    assert_eq!((len(&objects, &scope, a), objects.elements_kind(&scope, a)), (11, Dictionary));
    objects.define_index(&scope, a, 1_000_000, DATA, scope.immediate(int(1))).unwrap();
    assert_eq!(len(&objects, &scope, a), 1_000_001);
    objects.define_index(&scope, a, 7, DATA, scope.immediate(int(7))).unwrap();
    assert_eq!(len(&objects, &scope, a), 1_000_001);
    // The highest index there is gives the highest length, which is not an int32.
    assert!(assign(&objects, &scope, a, u32::MAX - 1, int(1)));
    assert_eq!(len(&objects, &scope, a), u32::MAX);
    let stored = objects.get_own(&scope, a, LENGTH).map(|(value, _)| scope.get(value).as_f64());
    assert_eq!(stored, Some(Some(4_294_967_295.0)));
    // The short way declines a store far past the end, and changes nothing.
    let b = array(&objects, &scope, 0);
    assert!(!put(&objects, &scope, b, 5_000, int(1)));
    assert_eq!(len(&objects, &scope, b), 0);
    assert!(assign(&objects, &scope, b, 5_000, int(1)));
    assert_eq!((len(&objects, &scope, b), objects.elements_kind(&scope, b)), (5_001, Dictionary));
}

#[test]
fn a_shorter_length_cuts_the_elements_off() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let fill = |array: Local, step: u32| {
        for i in 0..10 {
            let inner = scope.child();
            let element = objects.create(&inner, PLAIN).unwrap();
            objects.define_index(&inner, array, i * step, DATA, element).unwrap();
        }
        heap.collect();
        heap.used_bytes()
    };
    let a = array(&objects, &scope, 0);
    objects.reserve_elements(&scope, a, 10).unwrap();
    let before = fill(a, 1);
    assert!(objects.set_array_length(&scope, a, 4).unwrap());
    heap.collect();
    // The six elements past the new end are let go of, and the array keeps its memory and its kind.
    assert_eq!(before - heap.used_bytes(), 6 * OBJECT_BYTES);
    assert_eq!((len(&objects, &scope, a), objects.elements_len(&scope, a)), (4, 4));
    assert_eq!((objects.elements_kind(&scope, a), objects.elements_capacity(&scope, a)), (Packed, 10));
    assert!(matches!(objects.get_index(&scope.child(), a, 4), Found::Absent));
    assert!(matches!(objects.get_index(&scope.child(), a, 3), Found::Data(_)));
    // The next store is at the new end.
    assert!(put(&objects, &scope, a, 4, int(4)));
    assert_eq!(len(&objects, &scope, a), 5);
    // A longer length has nothing new in it.
    assert!(objects.set_array_length(&scope, a, 100).unwrap());
    assert_eq!((len(&objects, &scope, a), objects.elements_len(&scope, a)), (100, 5));
    assert_eq!((at(&objects, &scope, a, 50), objects.elements_kind(&scope, a)), (None, Packed));
    assert!(put(&objects, &scope, a, 8, int(8)));
    assert_eq!((len(&objects, &scope, a), objects.elements_len(&scope, a)), (100, 9));
    assert_eq!((at(&objects, &scope, a, 6), objects.elements_kind(&scope, a)), (None, Holey));
    assert!(objects.set_array_length(&scope, a, 100).unwrap() && objects.set_array_length(&scope, a, 0).unwrap());
    assert_eq!((len(&objects, &scope, a), objects.elements_len(&scope, a)), (0, 0));
    assert_eq!(indices(&objects, &scope, a), []);
    // Elements that are far apart are cut the same.
    let d = array(&objects, &scope, 0);
    let before = fill(d, 2_000);
    assert_eq!((objects.elements_kind(&scope, d), len(&objects, &scope, d)), (Dictionary, 18_001));
    assert!(objects.set_array_length(&scope, d, 6_001).unwrap());
    heap.collect();
    assert_eq!(before - heap.used_bytes(), 6 * OBJECT_BYTES);
    assert_eq!((len(&objects, &scope, d), indices(&objects, &scope, d)), (6_001, vec![0, 2_000, 4_000, 6_000]));
    assert!(objects.set_array_length(&scope, d, 6_000).unwrap());
    assert_eq!((len(&objects, &scope, d), indices(&objects, &scope, d)), (6_000, vec![0, 2_000, 4_000]));
}

#[test]
fn cutting_stops_at_an_element_that_cannot_be_deleted() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    for way in 0..3 {
        let a = array(&objects, &scope, 0);
        (0..10).for_each(|i| assert!(put(&objects, &scope, a, i, int(i))));
        let fixed = Descriptor { configurable: Some(false), ..Descriptor::default() };
        assert!(objects.define_property(&scope, a, idx(6), fixed, never).unwrap());
        match way {
            0 => assert!(!objects.set_array_length(&scope, a, 2).unwrap()),
            1 => assert_eq!(assign_length(&objects, &scope, a, int(2)), "refused"),
            _ => {
                let cut = Descriptor { value: Some(scope.immediate(int(2))), writable: Some(false), ..fixed };
                assert!(!define_length(&objects, &scope, a, cut));
            }
        }
        // Everything above the element is gone, and the length is just past it.
        assert_eq!((len(&objects, &scope, a), indices(&objects, &scope, a)), (7, (0..7).collect::<Vec<_>>()));
        assert_eq!(at(&objects, &scope, a, 6), Some(int(6)));
        // A cut that was also to make the length read-only has done that.
        assert_eq!(length_is_writable(&objects, &scope, a), way != 2);
    }
}

#[test]
fn a_length_that_cannot_change_takes_no_element_past_it() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let a = array(&objects, &scope, 0);
    (0..3).for_each(|i| assert!(put(&objects, &scope, a, i, int(i))));
    assert!(objects.set_array_length(&scope, a, 5).unwrap());
    // What cannot be said of a length is refused, and it stays writable.
    let get = Descriptor { get: Some(a), ..Descriptor::default() };
    let shown = Descriptor { enumerable: Some(true), ..Descriptor::default() };
    let loose = Descriptor { configurable: Some(true), ..Descriptor::default() };
    assert!([get, shown, loose].into_iter().all(|descriptor| !define_length(&objects, &scope, a, descriptor)));
    assert!(length_is_writable(&objects, &scope, a));
    assert_eq!(objects.elements_kind(&scope, a), PackedInt);
    let fix = Descriptor { writable: Some(false), ..Descriptor::default() };
    assert!(define_length(&objects, &scope, a, fix));
    assert!(!length_is_writable(&objects, &scope, a));
    assert_eq!(len(&objects, &scope, a), 5);
    // From here on the short way declines every store.
    assert_eq!(objects.elements_kind(&scope, a), Dictionary);
    assert!(!put(&objects, &scope, a, 1, int(11)));
    // An element that is there can be written and a hole below the length filled; nothing goes at or past it.
    assert!(assign(&objects, &scope, a, 1, int(11)) && assign(&objects, &scope, a, 3, int(13)));
    assert!(!assign(&objects, &scope, a, 5, int(15)));
    let data = |value: u32| Descriptor {
        value: Some(scope.immediate(int(value))),
        writable: Some(true),
        enumerable: Some(true),
        configurable: Some(true),
        ..Descriptor::default()
    };
    assert!(!objects.define_property(&scope, a, idx(7), data(7), never).unwrap());
    assert_eq!(objects.define_index(&scope, a, 9, DATA, scope.immediate(int(9))), Err(DefineError::NotExtensible));
    assert!(objects.define_property(&scope, a, idx(4), data(14), never).unwrap());
    assert_eq!((len(&objects, &scope, a), indices(&objects, &scope, a)), (5, vec![0, 1, 2, 3, 4]));
    assert_eq!(at(&objects, &scope, a, 1), Some(int(11)));
    // The length takes the value it has and no other, in any of the three ways.
    for (length, taken) in [(5, true), (4, false), (6, false)] {
        let value = Descriptor { value: Some(scope.immediate(int(length))), ..Descriptor::default() };
        assert_eq!(define_length(&objects, &scope, a, value), taken);
    }
    assert!(define_length(&objects, &scope, a, fix));
    assert!(!define_length(&objects, &scope, a, Descriptor { writable: Some(true), ..Descriptor::default() }));
    // An assignment is refused before anyone asks whether the value is a length.
    assert_eq!(assign_length(&objects, &scope, a, int(5)), "refused");
    assert_eq!(assign_length(&objects, &scope, a, UNDEFINED), "refused");
    assert!(!objects.set_array_length(&scope, a, 0).unwrap());
    assert_eq!((len(&objects, &scope, a), indices(&objects, &scope, a).len()), (5, 5));
    // A name is no element.
    objects.define_own(&scope, a, PropertyKey::string(9), DATA, scope.immediate(int(9))).unwrap();
    assert!(objects.delete(&scope, a, idx(4)) && !objects.delete(&scope, a, LENGTH));
    assert_eq!(len(&objects, &scope, a), 5);
}

#[test]
fn a_store_to_the_length_is_never_cached_and_takes_only_a_length() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let a = array(&objects, &scope, 0);
    (0..3).for_each(|i| assert!(put(&objects, &scope, a, i, int(i))));
    assert_eq!(objects.lookup_set(&scope, a, LENGTH), StoreLookup::Uncacheable);
    assert!(matches!(objects.lookup_set(&scope, a, PropertyKey::string(5)), StoreLookup::Add { .. }));
    // On any other object the same key is a property like the rest.
    let plain = objects.create(&scope, PLAIN).unwrap();
    objects.define_own(&scope, plain, LENGTH, DATA, scope.immediate(int(0))).unwrap();
    assert_eq!(objects.lookup_set(&scope, plain, LENGTH), StoreLookup::Own { slot: SlotIndex::inline(0) });
    assert_eq!(assign_length(&objects, &scope, plain, UNDEFINED), "done");
    // What is not a length is handed back for the caller to convert, or to throw.
    let not_lengths =
        [UNDEFINED, Value::int32(-1), Value::from_f64(1.5), Value::from_f64(-1.0), Value::from_f64(4_294_967_296.0)];
    for value in not_lengths.into_iter().chain([f64::NAN, f64::INFINITY].map(Value::from_f64)) {
        assert_eq!(assign_length(&objects, &scope, a, value), "not a length", "{value:?}");
    }
    assert!(matches!(objects.set(&scope, a, LENGTH, plain).unwrap(), Stored::Length));
    assert_eq!((len(&objects, &scope, a), indices(&objects, &scope, a)), (3, vec![0, 1, 2]));
    // A number that is one is stored, as an int32 when it fits.
    for (value, length) in [(int(2), 2), (Value::from_f64(7.0), 7), (Value::from_f64(-0.0), 0)] {
        assert_eq!(assign_length(&objects, &scope, a, value), "done");
        assert_eq!(len(&objects, &scope, a), length);
        assert_eq!(objects.get_own(&scope, a, LENGTH).map(|(value, _)| scope.get(value)), Some(int(length)));
    }
    let double = Descriptor { value: Some(scope.immediate(Value::from_f64(2.0))), ..Descriptor::default() };
    assert!(define_length(&objects, &scope, a, double));
    assert_eq!(objects.get_own(&scope, a, LENGTH).map(|(value, _)| scope.get(value)), Some(int(2)));
    assert_eq!(assign_length(&objects, &scope, a, Value::from_f64(4_294_967_295.0)), "done");
    assert_eq!((len(&objects, &scope, a), indices(&objects, &scope, a)), (u32::MAX, vec![]));
}

#[test]
fn an_array_stays_one_through_a_dictionary_of_names_and_as_a_prototype() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let a = array(&objects, &scope, 0);
    (0..3).for_each(|i| assert!(put(&objects, &scope, a, i, int(i))));
    // Names come and one goes: the shape is the array's own from here on.
    for k in 1..6 {
        objects.define_own(&scope, a, PropertyKey::string(k), DATA, scope.immediate(int(k))).unwrap();
    }
    assert_eq!(objects.delete_own(&scope, a, PropertyKey::string(2)), Deleted::Removed);
    assert!(objects.shapes().is_dictionary(objects.shape(&scope, a)) && objects.is_array(&scope, a));
    assert!(put(&objects, &scope, a, 3, int(3)));
    assert_eq!(len(&objects, &scope, a), 4);
    assert_eq!(assign_length(&objects, &scope, a, int(1)), "done");
    assert_eq!((len(&objects, &scope, a), indices(&objects, &scope, a)), (1, vec![0]));
    objects.define_own(&scope, a, PropertyKey::string(2), DATA, scope.immediate(int(2))).unwrap();
    assert_eq!(len(&objects, &scope, a), 1);
    // An array that is a prototype, as the one of all arrays is.
    let proto = array(&objects, &scope, 0);
    let id = objects.as_prototype(&scope, proto);
    let child = objects.create_array(&scope, Root { proto: Some(id), ..ARRAY }, LENGTH, 0).unwrap();
    objects.define_index(&scope, proto, 4, DATA, scope.immediate(int(4))).unwrap();
    assert!(objects.is_array(&scope, proto) && objects.any_prototype_has_elements());
    assert_eq!((len(&objects, &scope, proto), len(&objects, &scope, child)), (5, 0));
    assert_eq!(assign_length(&objects, &scope, proto, int(2)), "done");
    assert_eq!((len(&objects, &scope, proto), indices(&objects, &scope, proto)), (2, vec![]));
    // With an element on a prototype every new index goes the long way, which raises the length as well.
    assert!(!put(&objects, &scope, child, 2, int(2)) && assign(&objects, &scope, child, 2, int(2)));
    assert_eq!(len(&objects, &scope, child), 3);
    assert!(objects.set_proto(&scope, child, None) && objects.is_array(&scope, child));
    assert!(assign(&objects, &scope, child, 3, int(3)));
    assert_eq!(len(&objects, &scope, child), 4);
    // An array that takes no new keys takes no new element, and its length can still go anywhere.
    objects.prevent_extensions(&scope, child);
    assert!(!assign(&objects, &scope, child, 9, int(9)));
    assert_eq!(len(&objects, &scope, child), 4);
    assert!(objects.set_array_length(&scope, child, 9).unwrap() && objects.set_array_length(&scope, child, 3).unwrap());
    assert_eq!((len(&objects, &scope, child), indices(&objects, &scope, child)), (3, vec![2]));
}

#[test]
#[should_panic(expected = "create_array")]
fn an_array_is_not_made_by_create() {
    let (heap, objects) = (stressed(), Objects::new());
    let _ = objects.create(&heap.scope(), ARRAY);
}

#[test]
#[should_panic(expected = "CLASS_ARRAY")]
fn an_array_has_the_class_of_arrays() {
    let (heap, objects) = (stressed(), Objects::new());
    let _ = objects.create_array(&heap.scope(), PLAIN, LENGTH, 0);
}

#[test]
#[should_panic(expected = "in the object")]
fn an_array_keeps_its_length_in_the_object() {
    let (heap, objects) = (stressed(), Objects::new());
    let _ = objects.create_array(&heap.scope(), Root { inline_slots: 2, reserved: 2, ..ARRAY }, LENGTH, 0);
}

#[test]
#[should_panic(expected = "one key")]
fn every_array_has_its_length_under_one_key() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    for key in [LENGTH, LENGTH, PropertyKey::string(1)] {
        let _ = objects.create_array(&scope, ARRAY, key, 0);
    }
}

#[test]
#[should_panic(expected = "converts")]
fn a_length_is_converted_before_it_is_defined() {
    let (heap, objects) = (stressed(), Objects::new());
    let scope = heap.scope();
    let a = array(&objects, &scope, 0);
    let value = Descriptor { value: Some(scope.immediate(Value::from_f64(1.5))), ..Descriptor::default() };
    let _ = define_length(&objects, &scope, a, value);
}

struct Random(u64);

impl Random {
    fn next(&mut self, below: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 20) % u64::from(below)) as u32
    }

    /// An index: mostly near the start, sometimes far, sometimes the highest there are.
    fn index(&mut self) -> u32 {
        match self.next(24) {
            0 => self.next(4_000),
            1 => u32::MAX - 1 - self.next(3),
            _ => self.next(24),
        }
    }
}

/// What the specification says an array is: its elements, its length, and what may change.
struct Model {
    elements: BTreeMap<u32, (u32, Attributes)>,
    length: u32,
    writable: bool,
    extensible: bool,
    /// How many cuts stopped at an element, and how many elements a length that cannot change kept out.
    stops: u32,
    kept_out: u32,
}

impl Model {
    /// The loop of ArraySetLength: deletes from the top down to `new`, and stops at what cannot be deleted.
    fn cut(&mut self, new: u32) -> bool {
        while let Some((&index, &(_, attributes))) = self.elements.last_key_value() {
            if index < new {
                break;
            }
            if !attributes.contains(CONFIGURABLE) {
                (self.length, self.stops) = (index + 1, self.stops + 1);
                return false;
            }
            self.elements.remove(&index);
        }
        self.length = new;
        true
    }

    /// `array.length = new`.
    fn assign_length(&mut self, new: u32) -> bool {
        match (self.writable, new >= self.length) {
            (false, _) => false,
            (true, true) => {
                self.length = new;
                true
            }
            (true, false) => self.cut(new),
        }
    }

    /// `Object.defineProperty(array, "length", { value: new, writable: false })`.
    fn fix_length(&mut self, new: u32) -> bool {
        if new >= self.length {
            if !self.writable && new != self.length {
                return false;
            }
            (self.length, self.writable) = (new, false);
            return true;
        }
        if !self.writable {
            return false;
        }
        let reached = self.cut(new);
        self.writable = false;
        reached
    }

    /// `Object.defineProperty(array, index, { value, writable, enumerable: true, configurable })`.
    fn define(&mut self, index: u32, value: u32, attributes: Attributes) -> bool {
        if index >= self.length && !self.writable {
            self.kept_out += 1;
            return false;
        }
        match self.elements.get(&index) {
            None if !self.extensible => return false,
            Some(&(old, current)) if !current.contains(CONFIGURABLE) => {
                let read_only = !current.contains(WRITABLE);
                let changes = attributes.contains(CONFIGURABLE)
                    || (read_only && (attributes.contains(WRITABLE) || value != old));
                if changes {
                    return false;
                }
            }
            _ => {}
        }
        self.elements.insert(index, (value, attributes));
        self.length = self.length.max(index + 1);
        true
    }

    /// `array[index] = value`, with no element on any prototype.
    fn assign(&mut self, index: u32, value: u32) -> bool {
        match self.elements.get_mut(&index) {
            Some((_, attributes)) if !attributes.contains(WRITABLE) => false,
            Some((old, _)) => {
                *old = value;
                true
            }
            None => self.define(index, value, DATA),
        }
    }

    fn delete(&mut self, index: u32) -> bool {
        match self.elements.get(&index) {
            Some((_, attributes)) if !attributes.contains(CONFIGURABLE) => false,
            _ => {
                self.elements.remove(&index);
                true
            }
        }
    }
}

/// 150 arrays each go through 300 random stores, defines, deletes and lengths, held against the model. Every
/// other one is tame: its indices are near the start and its elements plain data, so that it stays an array of
/// values, where a store goes the short way.
#[test]
fn arrays_agree_with_the_specification_through_random_changes() {
    let stress = if cfg!(miri) { 1 } else { 11 };
    let heap = Heap::new(Config { nursery_bytes: 4096, stress, ..Config::default() });
    let objects = Objects::new();
    let scope = heap.scope();
    let (arrays, rounds) = if cfg!(miri) { (4, 80) } else { (150, 300) };
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    // Refusals, cuts that stopped early, elements kept out, lengths made read-only, and arrays of each kind.
    let (mut refused, mut stops, mut kept_out, mut fixed, mut sparse, mut dense) = (0u32, 0u32, 0u32, 0u32, 0u32, 0u32);
    for number in 0..arrays {
        let outer = scope.child();
        let a = array(&objects, &outer, 0);
        let tame = number % 2 == 0;
        let mut model =
            Model { elements: BTreeMap::new(), length: 0, writable: true, extensible: true, stops: 0, kept_out: 0 };
        for round in 0..rounds {
            let inner = outer.child();
            let value = number * 1_000 + round;
            let index = if tame { random.next(24) } else { random.index() };
            let length = match random.next(10) {
                0 if tame => random.next(200),
                0 => random.next(4_000),
                1 if !tame => u32::MAX - random.next(3),
                _ => random.next(28),
            };
            // A length as the int32 it is when it fits, or as a double.
            let number_of = |length: u32| match i32::try_from(length) {
                Ok(small) if round % 3 != 0 => Value::int32(small),
                _ => Value::from_f64(f64::from(length)),
            };
            let (did, expected) = match random.next(40) {
                0..=17 => (assign(&objects, &inner, a, index, int(value)), model.assign(index, value)),
                18..=24 => {
                    let (writable, configurable) = (tame || random.next(5) != 0, tame || random.next(5) != 0);
                    let descriptor = Descriptor {
                        value: Some(inner.immediate(int(value))),
                        writable: Some(writable),
                        enumerable: Some(true),
                        configurable: Some(configurable),
                        ..Descriptor::default()
                    };
                    let mut attributes = Attributes::ENUMERABLE;
                    for (on, flag) in [(writable, WRITABLE), (configurable, CONFIGURABLE)] {
                        attributes = if on { attributes.with(flag) } else { attributes };
                    }
                    let did = objects.define_property(&inner, a, idx(index), descriptor, never).unwrap();
                    (did, model.define(index, value, attributes))
                }
                25..=29 => (objects.delete(&inner, a, idx(index)), model.delete(index)),
                30..=35 => {
                    let said = assign_length(&objects, &inner, a, number_of(length));
                    assert!(said == "done" || said == "refused", "{said}");
                    (said == "done", model.assign_length(length))
                }
                36..=37 => (objects.set_array_length(&inner, a, length).unwrap(), model.assign_length(length)),
                38 if !tame && round > rounds / 2 && random.next(4) == 0 => {
                    let fix = Descriptor {
                        value: Some(inner.immediate(number_of(length))),
                        writable: Some(false),
                        ..Descriptor::default()
                    };
                    (define_length(&objects, &inner, a, fix), model.fix_length(length))
                }
                39 if round > rounds / 2 && random.next(6) == 0 => {
                    objects.prevent_extensions(&inner, a);
                    model.extensible = false;
                    (true, true)
                }
                _ => (assign(&objects, &inner, a, index, int(value)), model.assign(index, value)),
            };
            let what = format!("array {number}, round {round}, index {index}, length {length}");
            assert_eq!(did, expected, "{what}");
            refused += u32::from(!did);
            assert_eq!(len(&objects, &inner, a), model.length, "{what}");
            assert_eq!(length_is_writable(&objects, &inner, a), model.writable, "{what}");
            assert!(u64::from(objects.elements_len(&inner, a)) <= u64::from(model.length), "{what}");
            let own = |index: u32| {
                let found = objects.get_own_index(&inner, a, index);
                found.map(|(value, attributes)| (inner.get(value), attributes))
            };
            let modelled = |index: u32| model.elements.get(&index).map(|&(value, attributes)| (int(value), attributes));
            assert_eq!(own(index), modelled(index), "{what}");
            if round % 50 == 49 {
                let listed = objects.own_indices(&inner, a);
                let expected = model.elements.iter().map(|(&index, &(_, attributes))| (index, attributes));
                assert_eq!(listed, expected.collect::<Vec<_>>(), "{what}");
                listed.iter().for_each(|&(index, _)| assert_eq!(own(index), modelled(index), "{what}"));
            }
        }
        (stops, kept_out, fixed) = (stops + model.stops, kept_out + model.kept_out, fixed + u32::from(!model.writable));
        match objects.elements_kind(&outer, a) {
            Dictionary => sparse += 1,
            _ => dense += 1,
        }
    }
    if !cfg!(miri) {
        let seen = (refused, stops, kept_out, fixed, sparse, dense);
        assert!(refused > 3_000 && stops > 500 && kept_out > 50 && fixed > 15 && sparse > 50 && dense > 50, "{seen:?}");
    }
}
