//! An object on the heap (SG2 section 3).
//!
//! Its shape word holds the `ShapeId` in the low 32 bits, the elements kind above them and [`identity`] in the highest
//! 24. Its slots are the
//! shape's inline slots, then one for the overflow array, one for the elements array, then whatever the caller
//! asked for. Indices that an assignment would make are elements; any other property, sparse and non-default
//! indices included, is in the shape.
//!
//! Every function takes the innermost scope. Those that return `OutOfMemory` may collect. A [`Value`] they hand
//! back is stale after the next allocation.

use crate::{Attributes, PropertyKey, ShapeId, ShapeTable, SlotIndex};
use sg_heap::{Local, OutOfMemory, Scope, OBJECT};
use sg_value::Value;
use std::cell::Cell;

/// The layouts this crate allocates. A caller's own kinds start at `FIRST_FREE_KIND`.
pub const OBJECT_KIND: u16 = OBJECT | 1;
pub const SLOTS_KIND: u16 = OBJECT | 2;
pub const PAIR_KIND: u16 = OBJECT | 3;
/// The first of four, for `table.rs`.
pub(crate) const TABLE_KIND: u16 = OBJECT | 4;
pub(crate) const BUCKETS_KIND: u16 = OBJECT | 8;
pub const FIRST_FREE_KIND: u16 = OBJECT | 9;

/// How far past the last element a new one may be and still be an element.
const MAX_GAP: u32 = 1024;
/// Below this an element may be as far from the others as `MAX_GAP` allows. From it on, the elements array grows
/// for an index only while one in `MIN_DENSITY` of the indices it would cover is there.
const SPARSE_FROM: u32 = 1024;
const MIN_DENSITY: u64 = 8;
/// An object with more properties than this becomes a dictionary when one changes its attributes: each new shared
/// shape would copy the whole key list, and freezing makes one per key.
const MAX_SHARED_RECONFIGURE: u32 = 64;

/// Whether every element below the length is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Elements {
    Packed,
    Holey,
}

/// An own property: a data property's value, or an accessor's getter in `value` and its setter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Own {
    pub attributes: Attributes,
    pub value: Value,
    pub setter: Value,
}

const HOLEY: u64 = 1 << 32;
/// 7-bit class id stored in bits 33..40 of the shape word (between `HOLEY` and `IDENTITY_AT`).
pub const CLASS_AT: u32 = 33;
pub const CLASS_MASK: u64 = 0x7F;
const IDENTITY_AT: u32 = 40;

#[inline]
fn initial_shape_word(shape: ShapeId, shapes: &ShapeTable) -> u64 {
    let class = u64::from(shapes.class(shape));
    debug_assert!(class <= CLASS_MASK, "object class {class} exceeds 7-bit shape word field");
    u64::from(shape.to_bits()) | (class << CLASS_AT)
}

/// An object with no properties, the shape `shape` and `extra` slots of `undefined` for the caller.
pub fn new<'s>(
    scope: &'s Scope<Value>,
    shape: ShapeId,
    shapes: &ShapeTable,
    extra: u32,
) -> Result<Local<'s>, OutOfMemory> {
    assert_eq!(shapes.property_count(shape), 0, "a new object has no properties");
    let slots = u32::from(shapes.inline_slots(shape)) + 2 + extra;
    let object = scope.alloc(OBJECT_KIND, slots)?;
    scope.set_shape(object, initial_shape_word(shape, shapes));
    Ok(object)
}

/// An old-space object with no properties, the shape `shape`, `extra` slots of `undefined`, and an attached Rust
/// `payload` whose drop is queued until safe-point release after collection.
pub fn new_host<'s>(
    scope: &'s Scope<Value>,
    shape: ShapeId,
    shapes: &ShapeTable,
    extra: u32,
    payload: Box<dyn std::any::Any>,
) -> Result<Local<'s>, OutOfMemory> {
    assert_eq!(shapes.property_count(shape), 0, "a new object has no properties");
    let slots = u32::from(shapes.inline_slots(shape)) + 2 + extra;
    let object = scope.alloc_host(OBJECT_KIND, slots, payload)?;
    scope.set_shape(object, initial_shape_word(shape, shapes));
    Ok(object)
}

#[inline]
pub fn shape(scope: &Scope<Value>, object: Local) -> ShapeId {
    ShapeId::from_bits(scope.shape(object) as u32).expect("an object with a shape")
}

/// Gives the object another shape that stores the same values in the same slots: a changed prototype, or one that
/// takes no new keys.
pub fn set_shape(scope: &Scope<Value>, object: Local, shape: ShapeId) {
    let kind = scope.shape(object) & !u64::from(u32::MAX);
    scope.set_shape(object, kind | u64::from(shape.to_bits()));
}

/// A number that stays with the object when it moves or changes, for hashing: given when first asked for, the one after
/// `last`. Two objects can have the same one once 2^24 - 1 have been given.
pub fn identity(scope: &Scope<Value>, object: Local, last: &Cell<u32>) -> u32 {
    let word = scope.shape(object);
    let mut identity = (word >> IDENTITY_AT) as u32;
    if identity == 0 {
        identity = last.get() % 0xFF_FFFF + 1;
        last.set(identity);
        scope.set_shape(object, word | u64::from(identity) << IDENTITY_AT);
    }
    identity
}

pub fn elements(scope: &Scope<Value>, object: Local) -> Elements {
    match scope.shape(object) & HOLEY {
        0 => Elements::Packed,
        _ => Elements::Holey,
    }
}

fn set_holey(scope: &Scope<Value>, object: Local) {
    scope.set_shape(object, scope.shape(object) | HOLEY);
}

/// The object's slot for its overflow array; the elements array is in the one after.
#[inline]
fn overflow_at(scope: &Scope<Value>, shapes: &ShapeTable, object: Local) -> u32 {
    u32::from(shapes.inline_slots(shape(scope, object)))
}

/// Slot `index` of those `new` was asked for.
#[inline]
pub fn extra(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, index: u32) -> Value {
    scope.peek(object, overflow_at(scope, shapes, object) + 2 + index)
}

#[inline]
pub fn set_extra(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, index: u32, value: Local) {
    scope.store(object, overflow_at(scope, shapes, object) + 2 + index, value);
}

/// What a property's slot holds.
#[inline]
fn peek_slot(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, slot: SlotIndex) -> Value {
    match slot.as_inline() {
        Some(at) => scope.peek(object, at.into()),
        None => {
            let inner = scope.child();
            let array = inner.load(object, overflow_at(&inner, shapes, object));
            inner.peek(array, slot.as_overflow().expect("inline or overflow"))
        }
    }
}

fn store_slot(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, slot: SlotIndex, value: Local) {
    match slot.as_inline() {
        Some(at) => scope.store(object, at.into(), value),
        None => {
            let inner = scope.child();
            let array = inner.load(object, overflow_at(&inner, shapes, object));
            inner.store(array, slot.as_overflow().expect("inline or overflow"), value);
        }
    }
}

/// Empties a property's slot, so that it keeps nothing alive.
fn clear_slot(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, slot: SlotIndex) {
    let inner = scope.child();
    let hole = inner.immediate(Value::hole());
    store_slot(&inner, shapes, object, slot, hole);
}

/// How many slots the array in the object's slot `at` has; 0 when there is none.
fn array_slots(scope: &Scope<Value>, object: Local, at: u32) -> u32 {
    if !scope.peek(object, at).is_heap_pointer() {
        return 0;
    }
    let inner = scope.child();
    let array = inner.load(object, at);
    inner.slots(array)
}

/// Makes the array in the object's slot `at` have `slots` slots, keeping what it holds.
fn grow_array(scope: &Scope<Value>, object: Local, at: u32, slots: u32) -> Result<(), OutOfMemory> {
    let inner = scope.child();
    let longer = inner.alloc(SLOTS_KIND, slots)?;
    let old = array_slots(&inner, object, at);
    if old > 0 {
        let array = inner.load(object, at);
        for i in 0..old {
            let each = inner.child();
            let value = each.load(array, i);
            each.store(longer, i, value);
        }
    }
    inner.store(object, at, longer);
    Ok(())
}

// The elements array: how many indices it covers, how many of them are there, then one slot each, a hole for a
// missing one.

const FIRST_ELEMENT: u32 = 2;

fn length(scope: &Scope<Value>, shapes: &ShapeTable, object: Local) -> u32 {
    let at = overflow_at(scope, shapes, object) + 1;
    if !scope.peek(object, at).is_heap_pointer() {
        return 0;
    }
    let inner = scope.child();
    let array = inner.load(object, at);
    inner.peek(array, 0).as_int32().map_or(0, |n| n as u32)
}

/// The element at `index`, if there is one.
fn element(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, index: u32) -> Option<Value> {
    if index >= length(scope, shapes, object) {
        return None;
    }
    let inner = scope.child();
    let array = inner.load(object, overflow_at(&inner, shapes, object) + 1);
    let value = inner.peek(array, FIRST_ELEMENT + index);
    (value != Value::hole()).then_some(value)
}

fn set_element(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, index: u32, value: Local) {
    let inner = scope.child();
    let array = inner.load(object, overflow_at(&inner, shapes, object) + 1);
    inner.store(array, FIRST_ELEMENT + index, value);
}

/// How many elements there are; 0 also when there is no array.
fn present(scope: &Scope<Value>, shapes: &ShapeTable, object: Local) -> u32 {
    let at = overflow_at(scope, shapes, object) + 1;
    if !scope.peek(object, at).is_heap_pointer() {
        return 0;
    }
    let inner = scope.child();
    let array = inner.load(object, at);
    inner.peek(array, 1).as_int32().map_or(0, |n| n as u32)
}

fn set_present(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, count: u32) {
    let inner = scope.child();
    let array = inner.load(object, overflow_at(&inner, shapes, object) + 1);
    inner.store_immediate(array, 1, Value::int32(count as i32));
}

fn set_length(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, length: u32) {
    let inner = scope.child();
    let array = inner.load(object, overflow_at(&inner, shapes, object) + 1);
    inner.store_immediate(array, 0, Value::int32(length as i32));
}

/// Whether an elements array that covered `index` would still be full enough.
fn dense_enough(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, index: u32) -> bool {
    (u64::from(present(scope, shapes, object)) + 1) * MIN_DENSITY > u64::from(index)
}

/// Makes `index` an element if it is one or near enough to the others to become one.
pub fn add_element(
    scope: &Scope<Value>,
    shapes: &ShapeTable,
    object: Local,
    index: u32,
    value: Local,
) -> Result<bool, OutOfMemory> {
    let length = length(scope, shapes, object);
    if index >= length {
        if index - length > MAX_GAP {
            return Ok(false);
        }
        let at = overflow_at(scope, shapes, object) + 1;
        let slots = array_slots(scope, object, at);
        if index + FIRST_ELEMENT + 1 > slots {
            if index >= SPARSE_FROM && !dense_enough(scope, shapes, object, index) {
                return Ok(false);
            }
            grow_array(scope, object, at, (index + FIRST_ELEMENT + 1).next_power_of_two().max(8))?;
        }
        let inner = scope.child();
        let hole = inner.immediate(Value::hole());
        (length..index).for_each(|i| set_element(&inner, shapes, object, i, hole));
        set_length(&inner, shapes, object, index + 1);
        if index > length {
            set_holey(&inner, object);
        }
        set_present(&inner, shapes, object, present(&inner, shapes, object) + 1);
    } else if element(scope, shapes, object, index).is_none() {
        set_present(scope, shapes, object, present(scope, shapes, object) + 1);
    }
    set_element(scope, shapes, object, index, value);
    Ok(true)
}

/// Takes the element at `index` away, if there is one.
fn remove_element(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, index: u32) -> bool {
    if element(scope, shapes, object, index).is_none() {
        return false;
    }
    let inner = scope.child();
    let hole = inner.immediate(Value::hole());
    set_element(&inner, shapes, object, index, hole);
    set_present(&inner, shapes, object, present(&inner, shapes, object) - 1);
    if index + 1 == length(&inner, shapes, object) {
        set_length(&inner, shapes, object, index);
    } else {
        set_holey(&inner, object);
    }
    true
}

pub fn get(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, key: PropertyKey) -> Option<Own> {
    let undefined = Value::undefined();
    if let Some(value) = key.as_index().and_then(|index| element(scope, shapes, object, index)) {
        return Some(Own { attributes: Attributes::DATA, value, setter: undefined });
    }
    let property = shapes.lookup(shape(scope, object), key)?;
    let held = peek_slot(scope, shapes, object, property.slot);
    if !property.attributes.contains(Attributes::ACCESSOR) {
        return Some(Own { attributes: property.attributes, value: held, setter: undefined });
    }
    let inner = scope.child();
    let pair = inner.checked(held).expect("an accessor's pair");
    Some(Own { attributes: property.attributes, value: inner.peek(pair, 0), setter: inner.peek(pair, 1) })
}

/// Puts `held` in the shape under `key`, adding the key or changing its attributes. `is_element` says the object
/// has the key already, as an element.
fn define_in_shape(
    scope: &Scope<Value>,
    shapes: &mut ShapeTable,
    object: Local,
    key: PropertyKey,
    attributes: Attributes,
    held: Local,
    is_element: bool,
) -> Result<(), OutOfMemory> {
    let mut id = shape(scope, object);
    if let Some(property) = shapes.lookup(id, key) {
        if property.attributes != attributes {
            if shapes.property_count(id) > MAX_SHARED_RECONFIGURE && !shapes.is_dictionary(id) {
                id = shapes.to_dictionary(id);
                set_shape(scope, object, id);
            }
            set_shape(scope, object, shapes.reconfigure(id, key, attributes));
        }
        store_slot(scope, shapes, object, property.slot, held);
        return Ok(());
    }
    if key.as_index().is_some() && !shapes.is_dictionary(id) {
        id = shapes.to_dictionary(id);
        set_shape(scope, object, id);
    }
    let added = if is_element { shapes.move_element(id, key, attributes) } else { shapes.add(id, key, attributes) };
    let added = match added {
        Some(added) => added,
        None => {
            id = shapes.to_dictionary(id);
            set_shape(scope, object, id);
            shapes.add(id, key, attributes).ok_or(OutOfMemory)?
        }
    };
    if let Some(at) = added.slot.as_overflow() {
        let overflow = overflow_at(scope, shapes, object);
        if at >= array_slots(scope, object, overflow) {
            if let Err(error) = grow_array(scope, object, overflow, shapes.overflow_capacity(added.to)) {
                // A shared shape is not the object's until it is set; a dictionary already is.
                if shapes.is_dictionary(added.to) {
                    shapes.remove(added.to, key);
                }
                return Err(error);
            }
        }
    }
    set_shape(scope, object, added.to);
    store_slot(scope, shapes, object, added.slot, held);
    Ok(())
}

/// Converts `object` to dictionary mode in place if it is not already a dictionary,
/// avoiding chains of transient transition shapes when bulk-defining properties.
pub fn to_dictionary(scope: &Scope<Value>, shapes: &mut ShapeTable, object: Local) {
    let id = shape(scope, object);
    if !shapes.is_dictionary(id) {
        let own = shapes.to_dictionary(id);
        set_shape(scope, object, own);
    }
}

/// Takes `key` out of the shape, if it is there.
fn remove_from_shape(scope: &Scope<Value>, shapes: &mut ShapeTable, object: Local, key: PropertyKey) {
    let id = shape(scope, object);
    let Some(property) = shapes.lookup(id, key) else { return };
    clear_slot(scope, shapes, object, property.slot);
    let next = shapes.remove(id, key).unwrap_or_else(|| {
        let own = shapes.to_dictionary(id);
        shapes.remove(own, key);
        own
    });
    set_shape(scope, object, next);
}

/// Adds a data property or replaces whatever the key held. The caller has checked that it may.
pub fn define_data(
    scope: &Scope<Value>,
    shapes: &mut ShapeTable,
    object: Local,
    key: PropertyKey,
    attributes: Attributes,
    value: Local,
) -> Result<(), OutOfMemory> {
    if let Some(index) = key.as_index() {
        let in_shape = shapes.lookup(shape(scope, object), key).is_some();
        if attributes == Attributes::DATA && !in_shape && add_element(scope, shapes, object, index, value)? {
            return Ok(());
        }
        let is_element = element(scope, shapes, object, index).is_some();
        define_in_shape(scope, shapes, object, key, attributes, value, is_element)?;
        // An index is an element or in the shape, never both. The element goes once the other is there, so that
        // running out of memory loses nothing.
        remove_element(scope, shapes, object, index);
        return Ok(());
    }
    define_in_shape(scope, shapes, object, key, attributes, value, false)
}

/// As `define_data`, for a getter and setter; `attributes` has `ACCESSOR`.
pub fn define_accessor(
    scope: &Scope<Value>,
    shapes: &mut ShapeTable,
    object: Local,
    key: PropertyKey,
    attributes: Attributes,
    getter: Local,
    setter: Local,
) -> Result<(), OutOfMemory> {
    assert!(attributes.contains(Attributes::ACCESSOR), "an accessor says it is one");
    let inner = scope.child();
    let pair = inner.alloc(PAIR_KIND, 2)?;
    inner.store(pair, 0, getter);
    inner.store(pair, 1, setter);
    let is_element = key.as_index().is_some_and(|index| element(&inner, shapes, object, index).is_some());
    define_in_shape(&inner, shapes, object, key, attributes, pair, is_element)?;
    if let Some(index) = key.as_index() {
        remove_element(&inner, shapes, object, index);
    }
    Ok(())
}

/// Changes the value of a data property the object has. Never collects.
pub fn put(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, key: PropertyKey, value: Local) {
    if let Some(index) = key.as_index().filter(|&index| element(scope, shapes, object, index).is_some()) {
        return set_element(scope, shapes, object, index, value);
    }
    let property = shapes.lookup(shape(scope, object), key).expect("the object has the property");
    assert!(!property.attributes.contains(Attributes::ACCESSOR), "a data property");
    store_slot(scope, shapes, object, property.slot, value);
}

/// Deletes the property, if there is one. The caller has checked that it may. Never collects.
pub fn remove(scope: &Scope<Value>, shapes: &mut ShapeTable, object: Local, key: PropertyKey) {
    if !key.as_index().is_some_and(|index| remove_element(scope, shapes, object, index)) {
        remove_from_shape(scope, shapes, object, key);
    }
}

/// Takes away every index at or above `from`, whatever its attributes: the caller has checked that they may go.
/// Answers how many element slots and properties it looked at. Never collects.
pub fn truncate(scope: &Scope<Value>, shapes: &mut ShapeTable, object: Local, from: u32) -> u64 {
    let end = length(scope, shapes, object);
    if from < end {
        let mut gone = 0;
        for index in from..end {
            let inner = scope.child();
            if element(&inner, shapes, object, index).is_some() {
                gone += 1;
                let hole = inner.immediate(Value::hole());
                set_element(&inner, shapes, object, index, hole);
            }
        }
        set_present(scope, shapes, object, present(scope, shapes, object) - gone);
        set_length(scope, shapes, object, from);
    }
    let id = shape(scope, object);
    let past: Vec<PropertyKey> =
        shapes.properties(id).map(|(key, _)| key).filter(|key| key.as_index().is_some_and(|i| i >= from)).collect();
    for key in past {
        remove_from_shape(scope, shapes, object, key);
    }
    u64::from(end.saturating_sub(from)) + u64::from(shapes.property_count(shape(scope, object)))
}

/// The highest index at or above `from` that is not configurable. Elements are all configurable.
pub fn last_fixed_index(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, from: u32) -> Option<u32> {
    let properties = shapes.properties(shape(scope, object));
    let fixed = properties.filter(|(_, property)| !property.attributes.contains(Attributes::CONFIGURABLE));
    fixed.filter_map(|(key, _)| key.as_index()).filter(|&index| index >= from).max()
}

/// Appends the object's keys: indices in order, then strings and then symbols, each as they were added. Private
/// keys are left out.
pub fn own_keys(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, out: &mut Vec<PropertyKey>) {
    let start = out.len();
    let present = (0..length(scope, shapes, object)).filter(|&i| element(scope, shapes, object, i).is_some());
    out.extend(present.filter_map(PropertyKey::index));
    let id = shape(scope, object);
    out.extend(shapes.properties(id).map(|(key, _)| key).filter(|key| key.as_index().is_some()));
    out[start..].sort_unstable_by_key(|key| key.as_index());
    let named = || shapes.properties(id).map(|(key, _)| key).filter(|key| key.as_index().is_none());
    out.extend(named().filter(|key| !key.is_symbol() && !key.is_private()));
    out.extend(named().filter(|key| key.is_symbol()));
}

/// Appends the object's non-symbol, non-private keys paired with whether each is enumerable (`for-in` order:
/// ascending array indices, then string keys in insertion order) in a single pass over elements and shape.
pub fn own_for_in_keys(scope: &Scope<Value>, shapes: &ShapeTable, object: Local, out: &mut Vec<(PropertyKey, bool)>) {
    let start = out.len();
    let len = length(scope, shapes, object);
    for i in 0..len {
        if element(scope, shapes, object, i).is_some() {
            if let Some(k) = PropertyKey::index(i) {
                out.push((k, true));
            }
        }
    }
    let id = shape(scope, object);
    if !shapes.is_dictionary(id) {
        shapes.each_shared(id, |key, prop| {
            if !key.is_symbol() && !key.is_private() {
                out.push((key, prop.attributes.contains(Attributes::ENUMERABLE)));
            }
            true
        });
        return;
    }
    let mut has_shape_indices = false;
    for (key, prop) in shapes.properties(id) {
        if key.as_index().is_some() {
            out.push((key, prop.attributes.contains(Attributes::ENUMERABLE)));
            has_shape_indices = true;
        }
    }
    if has_shape_indices {
        out[start..].sort_unstable_by_key(|(key, _)| key.as_index());
    }
    for (key, prop) in shapes.properties(id) {
        if key.as_index().is_none() && !key.is_symbol() && !key.is_private() {
            out.push((key, prop.attributes.contains(Attributes::ENUMERABLE)));
        }
    }
}
