//! What an object without elements says about its properties from its shape alone: the lists behind `for-in`,
//! `Object.keys`, `Object.values` and `Object.assign`, and the fields of a property descriptor. Nothing here runs a
//! page's code, and nothing collects.
#![forbid(unsafe_code)]

use crate::ic::{class_of_word, elem_len_of, is_ic_class, ELEMENTS_SLOT, OVERFLOW_SLOT, PROTO_SLOT};
use crate::{property_key, vm_key, HeapStore, A, EXTRA, FIXED, PROTO};
use sg_object::{object, Attributes, ShapeId, SlotIndex};
use sg_value::{Kind, Value};
use sg_vm::{Class, Key, Listed, ShapeNow, Store, DESCRIPTOR_FIELDS};
use std::cell::Cell;

/// Longer chains of prototypes are left to the walk that asks each object.
const MOST_PROTOTYPES: usize = 16;
/// Set in the number of a place that is in the overflow array.
const OVERFLOW: u32 = 1 << 31;

fn place(slot: SlotIndex) -> u32 {
    match (slot.as_inline(), slot.as_overflow()) {
        (Some(inline), _) => u32::from(inline),
        (_, overflow) => OVERFLOW | overflow.expect("one or the other"),
    }
}

impl HeapStore {
    /// The shape of an object whose keys are all in it: no elements, no names from elsewhere, no code to ask.
    fn plain_shape(&self, object: Value) -> Option<ShapeId> {
        let word = self.heap.shape_of(object)?;
        if !is_ic_class(class_of_word(word)?) {
            return None;
        }
        let elements = self.heap.read_slot(object, ELEMENTS_SLOT)?;
        if elements.kind() == Kind::Object && self.heap.read_slot(elements, 0).and_then(elem_len_of) != Some(0) {
            return None;
        }
        ShapeId::from_bits(word as u32)
    }

    #[inline]
    pub(crate) fn shape_now_impl(&self, object: Value) -> Option<ShapeNow> {
        let sweeps = self.meta.shape_sweeps.get();
        let shape = i32::try_from(self.heap.shape_of(object)? as u32).ok()?;
        // The count stops at its end, and then says nothing any more.
        (sweeps != i32::MAX).then_some(ShapeNow { shape, sweeps })
    }

    pub(crate) fn listing_impl(&self, object: Value, what: Listed, out: &mut Vec<(Key, u32)>) -> Option<ShapeNow> {
        let id = self.plain_shape(object)?;
        let shapes = self.shapes.borrow();
        out.reserve(shapes.listed_count(id)? as usize);
        let taken = shapes.each_shared(id, |key, property| {
            if key.is_private() || !property.attributes.contains(Attributes::ENUMERABLE) {
                return true;
            }
            if key.is_symbol() {
                return what != Listed::Copy;
            }
            out.push((vm_key(key), place(property.slot)));
            what == Listed::Names || !property.attributes.contains(Attributes::ACCESSOR)
        });
        self.count_walked(out.len() as u64);
        if taken { self.shape_now_impl(object) } else { None }
    }

    pub(crate) fn inherits_no_names_impl(&self, object: Value) -> bool {
        let shapes = self.shapes.borrow();
        let mut next = object;
        for _ in 0..=MOST_PROTOTYPES {
            let Some(proto) = self.heap.read_slot(next, PROTO_SLOT) else { return false };
            if proto.kind() != Kind::Object {
                return true;
            }
            if self.plain_shape(proto).and_then(|id| shapes.listed_count(id)) != Some(0) {
                return false;
            }
            next = proto;
        }
        false
    }

    #[inline]
    pub(crate) fn listed_value_impl(&self, object: Value, place: u32) -> Value {
        let (holder, slot) = match place & OVERFLOW {
            0 => (Some(object), place),
            _ => (self.heap.read_slot(object, OVERFLOW_SLOT), place & !OVERFLOW),
        };
        holder.and_then(|holder| self.heap.read_slot(holder, slot)).expect("a place of the object's shape")
    }

    pub(crate) fn descriptor_fields_impl(&self, object: Value, object_proto: Value) -> Option<[Option<Value>; 6]> {
        let id = self.plain_shape(object).filter(|_| self.class(object) == Class::Ordinary)?;
        let shapes = self.shapes.borrow();
        let proto = self.heap.read_slot(object, PROTO_SLOT)?;
        if proto.kind() == Kind::Object {
            if proto.bits() != object_proto.bits() || self.heap.read_slot(proto, PROTO_SLOT)?.kind() == Kind::Object {
                return None;
            }
            let clean = self.plain_shape(proto).filter(|&id| !shapes.is_dictionary(id))?;
            if self.cached_shapes.no_descriptor_fields.get() != Some(clean) {
                if DESCRIPTOR_FIELDS.iter().any(|&field| shapes.lookup(clean, property_key(field)).is_some()) {
                    return None;
                }
                self.cached_shapes.no_descriptor_fields.set(Some(clean));
            }
        }
        let mut fields = [None; 6];
        let taken = shapes.each_shared(id, |key, property| {
            let Some(field) = DESCRIPTOR_FIELDS.iter().position(|&field| property_key(field) == key) else { return true };
            fields[field] = Some(self.listed_value_impl(object, place(property.slot)));
            !property.attributes.contains(Attributes::ACCESSOR)
        });
        taken.then_some(fields)
    }

    /// The elements are as long as the array: what is added later moves them, as it does those of `arguments`.
    pub(crate) fn packed_array_impl(&self, proto: &Cell<Value>, values: &[Cell<Value>]) -> Option<Value> {
        let length = Value::int32(i32::try_from(values.len()).ok()?);
        let word = self.root_word(Class::Array);
        let elements = match values {
            [] => Value::undefined(),
            _ => self.heap.alloc_nursery_dense_elements_fast(object::SLOTS_KIND, values, length)?,
        };
        let slots = [(ELEMENTS_SLOT, elements), (EXTRA + A, length)];
        self.heap.alloc_nursery_object_fast(object::OBJECT_KIND, EXTRA + FIXED, word, EXTRA + PROTO, proto.get(), &slots)
    }
}
