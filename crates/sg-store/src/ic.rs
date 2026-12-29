//! Inline-cache fast paths and planning helpers for [`HeapStore`].
#![forbid(unsafe_code)]

use crate::{pack_tag, property_key, HeapStore, A, B, INLINE, PROTO, SCRIPT};
use sg_object::{object, Attributes};
use sg_value::Value;
use sg_vm::{
    names, Class, Key, PropIc, IC_ARRAY_LENGTH, IC_ELEM_DENSE, IC_FLAG_OVERFLOW, IC_FLAG_WRITABLE, IC_OWN_INLINE,
    IC_OWN_OVERFLOW, IC_PROTO_DATA, IC_TRANSITION_INLINE,
};

pub(crate) const OVERFLOW_SLOT: u32 = INLINE as u32;
pub(crate) const ELEMENTS_SLOT: u32 = INLINE as u32 + 1;
pub(crate) const PROTO_SLOT: u32 = INLINE as u32 + 2 + PROTO;
pub(crate) const ARRAY_LENGTH_SLOT: u32 = INLINE as u32 + 2 + A;
pub(crate) const FN_ENV_SLOT: u32 = INLINE as u32 + 2 + B;

#[inline(always)]
fn is_ic_class(c: Class) -> bool {
    matches!(c, Class::Ordinary | Class::Array | Class::Function | Class::Error)
}

#[inline(always)]
fn elem_len_of(v: Value) -> Option<u32> {
    v.as_int32().and_then(|n| u32::try_from(n).ok())
}

impl HeapStore {
    pub(crate) fn with_elements_impl<R>(&self, object: Value, f: impl FnOnce(&[Value]) -> R) -> Option<R> {
        let shapes = self.shapes.borrow();
        self.heap.lend_dense_elements(
            object,
            object::OBJECT_KIND,
            ELEMENTS_SLOT,
            elem_len_of,
            |raw| {
                sg_object::ShapeId::from_bits(raw)
                    .and_then(|id| Class::from_u8(shapes.class(id)))
                    .is_some_and(Class::stores_its_indices)
            },
            f,
        )
    }

    #[inline]
    pub(crate) fn object_shape_impl(&self, object: Value) -> u32 {
        if object.kind() != sg_value::Kind::Object {
            return 0;
        }
        self.heap.shape_of(object).map_or(0, |w| w as u32)
    }

    #[inline]
    pub(crate) fn env_get_impl(&self, env: Value, depth: u8, slot: u16) -> Value {
        if let Some(v) = self.heap.env_get_fast(env, crate::ENV_KIND, object::OBJECT_KIND, FN_ENV_SLOT, depth, u32::from(slot)) {
            return v;
        }
        self.with(env, |scope, env| {
            let at = self.env_at(scope, env, depth);
            scope.peek(at, u32::from(slot) + 1)
        })
    }

    #[inline]
    pub(crate) fn env_set_impl(&self, env: Value, depth: u8, slot: u16, value: Value) {
        if self.heap.env_set_fast(env, crate::ENV_KIND, object::OBJECT_KIND, FN_ENV_SLOT, depth, u32::from(slot), value) {
            return;
        }
        self.with(env, |scope, env| {
            let at = self.env_at(scope, env, depth);
            scope.store(at, u32::from(slot) + 1, crate::handle(scope, value));
        });
    }

    #[inline]
    pub(crate) fn ic_get_impl(&self, object: Value, ic: PropIc) -> Option<Value> {
        match ic.kind {
            IC_OWN_INLINE => self.heap.read_slot_if_shape(object, ic.shape, ic.slot),
            IC_OWN_OVERFLOW => self.heap.read_overflow_if_shape(object, ic.shape, OVERFLOW_SLOT, ic.slot),
            IC_ARRAY_LENGTH => self.heap.read_slot_if_shape(object, ic.shape, ARRAY_LENGTH_SLOT),
            IC_PROTO_DATA => {
                let ov = (ic.flags & IC_FLAG_OVERFLOW != 0).then_some(OVERFLOW_SLOT);
                self.heap.read_proto_if_shape(object, ic.shape, PROTO_SLOT, ic.p1_shape, ic.p2_shape, ic.slot, ov)
            }
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn ic_set_impl(&self, object: Value, ic: PropIc, value: Value) -> bool {
        match ic.kind {
            IC_OWN_INLINE if ic.flags & IC_FLAG_WRITABLE != 0 => {
                self.heap.write_slot_if_shape(object, ic.shape, ic.slot, value)
            }
            IC_OWN_OVERFLOW if ic.flags & IC_FLAG_WRITABLE != 0 => {
                self.heap.write_overflow_if_shape(object, ic.shape, OVERFLOW_SLOT, ic.slot, value)
            }
            IC_TRANSITION_INLINE => self.heap.transition_inline_if_shape(
                object,
                ic.shape,
                PROTO_SLOT,
                ic.p1_shape,
                ic.p2_shape,
                ic.to_shape,
                ic.slot,
                value,
            ),
            _ => false,
        }
    }

    pub(crate) fn ic_plan_get_impl(&self, object: Value, key: Key) -> Option<PropIc> {
        if object.kind() != sg_value::Kind::Object || matches!(key, Key::Index(_) | Key::Private(_)) {
            return None;
        }
        let shape_bits = self.heap.shape_of(object)? as u32;
        let shape_id = sg_object::ShapeId::from_bits(shape_bits)?;
        let shapes = self.shapes.borrow();
        if shapes.is_dictionary(shape_id) {
            return None;
        }
        let class = Class::from_u8(shapes.class(shape_id))?;
        if !is_ic_class(class) {
            return None;
        }
        if class == Class::Array && key == names::LENGTH {
            return Some(PropIc {
                shape: shape_bits,
                p1_shape: 0,
                p2_shape: 0,
                to_shape: 0,
                slot: ARRAY_LENGTH_SLOT,
                kind: IC_ARRAY_LENGTH,
                flags: 0,
                _pad: 0,
            });
        }
        let pkey = property_key(key);
        if let Some(prop) = shapes.lookup(shape_id, pkey) {
            if prop.attributes.contains(Attributes::ACCESSOR) {
                return None;
            }
            let flags = if prop.attributes.contains(Attributes::WRITABLE) { IC_FLAG_WRITABLE } else { 0 };
            return Some(match prop.slot.as_inline() {
                Some(slot) => PropIc {
                    shape: shape_bits,
                    p1_shape: 0,
                    p2_shape: 0,
                    to_shape: 0,
                    slot: u32::from(slot),
                    kind: IC_OWN_INLINE,
                    flags,
                    _pad: 0,
                },
                None => PropIc {
                    shape: shape_bits,
                    p1_shape: 0,
                    p2_shape: 0,
                    to_shape: 0,
                    slot: prop.slot.as_overflow()?,
                    kind: IC_OWN_OVERFLOW,
                    flags,
                    _pad: 0,
                },
            });
        }
        self.plan_proto_get(object, shape_bits, &shapes, pkey)
    }

    fn plan_proto_get(
        &self,
        object: Value,
        shape_bits: u32,
        shapes: &sg_object::ShapeTable,
        pkey: sg_object::PropertyKey,
    ) -> Option<PropIc> {
        let p1 = self.heap.read_slot(object, PROTO_SLOT)?;
        if p1.kind() != sg_value::Kind::Object {
            return None;
        }
        let p1_bits = self.heap.shape_of(p1)? as u32;
        let p1_id = sg_object::ShapeId::from_bits(p1_bits)?;
        if shapes.is_dictionary(p1_id) || !Class::from_u8(shapes.class(p1_id)).is_some_and(is_ic_class) {
            return None;
        }
        if let Some(prop) = shapes.lookup(p1_id, pkey) {
            if prop.attributes.contains(Attributes::ACCESSOR) {
                return None;
            }
            let (slot, flags) = match prop.slot.as_inline() {
                Some(s) => (u32::from(s), 0),
                None => (prop.slot.as_overflow()?, IC_FLAG_OVERFLOW),
            };
            return Some(PropIc {
                shape: shape_bits,
                p1_shape: p1_bits,
                p2_shape: 0,
                to_shape: 0,
                slot,
                kind: IC_PROTO_DATA,
                flags,
                _pad: 0,
            });
        }
        let p2 = self.heap.read_slot(p1, PROTO_SLOT)?;
        if p2.kind() != sg_value::Kind::Object {
            return None;
        }
        let p2_bits = self.heap.shape_of(p2)? as u32;
        let p2_id = sg_object::ShapeId::from_bits(p2_bits)?;
        if shapes.is_dictionary(p2_id) || !Class::from_u8(shapes.class(p2_id)).is_some_and(is_ic_class) {
            return None;
        }
        let prop = shapes.lookup(p2_id, pkey)?;
        if prop.attributes.contains(Attributes::ACCESSOR) {
            return None;
        }
        let (slot, flags) = match prop.slot.as_inline() {
            Some(s) => (u32::from(s), 0),
            None => (prop.slot.as_overflow()?, IC_FLAG_OVERFLOW),
        };
        Some(PropIc {
            shape: shape_bits,
            p1_shape: p1_bits,
            p2_shape: p2_bits,
            to_shape: 0,
            slot,
            kind: IC_PROTO_DATA,
            flags,
            _pad: 0,
        })
    }

    pub(crate) fn ic_plan_set_impl(&self, object: Value, from_shape: u32, key: Key) -> Option<PropIc> {
        if object.kind() != sg_value::Kind::Object || matches!(key, Key::Index(_) | Key::Private(_)) {
            return None;
        }
        let to_bits = self.heap.shape_of(object)? as u32;
        let to_id = sg_object::ShapeId::from_bits(to_bits)?;
        let shapes = self.shapes.borrow();
        if shapes.is_dictionary(to_id) {
            return None;
        }
        let class = Class::from_u8(shapes.class(to_id))?;
        if !is_ic_class(class) || (class == Class::Array && key == names::LENGTH) {
            return None;
        }
        let pkey = property_key(key);
        let prop = shapes.lookup(to_id, pkey)?;
        if prop.attributes.contains(Attributes::ACCESSOR) || !prop.attributes.contains(Attributes::WRITABLE) {
            return None;
        }
        if to_bits == from_shape {
            return Some(match prop.slot.as_inline() {
                Some(slot) => PropIc {
                    shape: to_bits,
                    p1_shape: 0,
                    p2_shape: 0,
                    to_shape: 0,
                    slot: u32::from(slot),
                    kind: IC_OWN_INLINE,
                    flags: IC_FLAG_WRITABLE,
                    _pad: 0,
                },
                None => PropIc {
                    shape: to_bits,
                    p1_shape: 0,
                    p2_shape: 0,
                    to_shape: 0,
                    slot: prop.slot.as_overflow()?,
                    kind: IC_OWN_OVERFLOW,
                    flags: IC_FLAG_WRITABLE,
                    _pad: 0,
                },
            });
        }
        let slot = prop.slot.as_inline()?;
        let from_id = sg_object::ShapeId::from_bits(from_shape)?;
        if shapes.is_dictionary(from_id)
            || !shapes.is_extensible(from_id)
            || !Class::from_u8(shapes.class(from_id)).is_some_and(is_ic_class)
            || shapes.lookup(from_id, pkey).is_some()
        {
            return None;
        }
        let (p1_bits, p2_bits) = self.plan_transition_protos(object, &shapes, pkey)?;
        Some(PropIc {
            shape: from_shape,
            p1_shape: p1_bits,
            p2_shape: p2_bits,
            to_shape: to_bits,
            slot: u32::from(slot),
            kind: IC_TRANSITION_INLINE,
            flags: IC_FLAG_WRITABLE,
            _pad: 0,
        })
    }

    fn plan_transition_protos(
        &self,
        object: Value,
        shapes: &sg_object::ShapeTable,
        pkey: sg_object::PropertyKey,
    ) -> Option<(u32, u32)> {
        let p1 = self.heap.read_slot(object, PROTO_SLOT)?;
        if p1.kind() != sg_value::Kind::Object {
            return Some((0, 0));
        }
        let p1_bits = self.heap.shape_of(p1)? as u32;
        let p1_id = sg_object::ShapeId::from_bits(p1_bits)?;
        if shapes.is_dictionary(p1_id)
            || !Class::from_u8(shapes.class(p1_id)).is_some_and(is_ic_class)
            || shapes.lookup(p1_id, pkey).is_some()
        {
            return None;
        }
        let p2 = self.heap.read_slot(p1, PROTO_SLOT)?;
        if p2.kind() != sg_value::Kind::Object {
            return Some((p1_bits, 0));
        }
        let p2_bits = self.heap.shape_of(p2)? as u32;
        let p2_id = sg_object::ShapeId::from_bits(p2_bits)?;
        if shapes.is_dictionary(p2_id)
            || !Class::from_u8(shapes.class(p2_id)).is_some_and(is_ic_class)
            || shapes.lookup(p2_id, pkey).is_some()
        {
            return None;
        }
        let p3 = self.heap.read_slot(p2, PROTO_SLOT)?;
        if p3.kind() == sg_value::Kind::Object {
            return None;
        }
        Some((p1_bits, p2_bits))
    }

    #[inline]
    pub(crate) fn ic_get_elem_impl(&self, object: Value, index: u32) -> Option<Value> {
        let shapes = self.shapes.borrow();
        self.heap.read_dense_element(
            object,
            object::OBJECT_KIND,
            ELEMENTS_SLOT,
            index,
            Value::hole(),
            elem_len_of,
            |raw| {
                sg_object::ShapeId::from_bits(raw)
                    .and_then(|id| Class::from_u8(shapes.class(id)))
                    .is_some_and(|c| matches!(c, Class::Array | Class::Ordinary))
            },
        )
    }

    #[inline]
    pub(crate) fn ic_set_elem_impl(&self, object: Value, index: u32, value: Value) -> bool {
        let shapes = self.shapes.borrow();
        self.heap.write_dense_element(
            object,
            object::OBJECT_KIND,
            ELEMENTS_SLOT,
            index,
            value,
            Value::hole(),
            elem_len_of,
            |raw| {
                sg_object::ShapeId::from_bits(raw)
                    .and_then(|id| Class::from_u8(shapes.class(id)))
                    .is_some_and(|c| matches!(c, Class::Array | Class::Ordinary))
            },
        )
    }

    pub(crate) fn ic_plan_elem_impl(&self, object: Value) -> Option<PropIc> {
        if object.kind() != sg_value::Kind::Object {
            return None;
        }
        let shape_bits = self.heap.shape_of(object)? as u32;
        let shape_id = sg_object::ShapeId::from_bits(shape_bits)?;
        let shapes = self.shapes.borrow();
        let class = Class::from_u8(shapes.class(shape_id))?;
        if !matches!(class, Class::Array | Class::Ordinary) {
            return None;
        }
        Some(PropIc {
            shape: shape_bits,
            p1_shape: 0,
            p2_shape: 0,
            to_shape: 0,
            slot: 0,
            kind: IC_ELEM_DENSE,
            flags: 0,
            _pad: 0,
        })
    }

    #[inline(always)]
    pub(crate) fn script_function_tag_impl(&self, realm: u32) -> u32 {
        pack_tag(SCRIPT, realm) as u32
    }
}
