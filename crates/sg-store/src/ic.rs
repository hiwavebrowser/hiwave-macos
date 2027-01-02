//! Inline-cache fast paths and planning helpers for [`HeapStore`].
#![forbid(unsafe_code)]

use crate::{attrs, handle, oom, pack_tag, property_key, vm_key, HeapStore, A, B, INLINE, PROTO, SCRIPT};
use sg_heap::{PropRead, PropReadResult, PropWrite};
use sg_object::{object, Attributes};
use sg_value::Value;
use sg_vm::{
    names, Attrs, Class, Key, OutOfMemory, Own, PropIc, Store, IC_ARRAY_LENGTH, IC_ELEM_DENSE, IC_ELEM_TYPED,
    IC_FLAG_OVERFLOW, IC_FLAG_WRITABLE, IC_KEYED_OWN_INLINE, IC_KEYED_OWN_OVERFLOW, IC_OWN_INLINE, IC_OWN_OVERFLOW, IC_PROTO_DATA,
    IC_PROTO_GETTER, IC_PROTO_MISSING, IC_PROTO_SETTER, IC_TRANSITION_INLINE, IC_TRANSITION_OVERFLOW,
};
use std::cell::Cell;

/// Maximum prototype chain depth cached by `IC_PROTO_DATA`, `IC_PROTO_GETTER`, and `IC_TRANSITION_*`.
const MAX_PROTO_HOPS: u8 = 15;

pub(crate) const OVERFLOW_SLOT: u32 = INLINE as u32;
pub(crate) const ELEMENTS_SLOT: u32 = INLINE as u32 + 1;
pub(crate) const PROTO_SLOT: u32 = INLINE as u32 + 2 + PROTO;
pub(crate) const ARRAY_LENGTH_SLOT: u32 = INLINE as u32 + 2 + A;
pub(crate) const ARRAY_LENGTH_WRITABLE_SLOT: u32 = INLINE as u32 + 2 + B;
pub(crate) const FN_ENV_SLOT: u32 = INLINE as u32 + 2 + B;

#[inline(always)]
pub(crate) fn class_of_word(word: u64) -> Option<Class> {
    Class::from_u8(((word >> object::CLASS_AT) & object::CLASS_MASK) as u8)
}

#[inline(always)]
pub(crate) fn is_ic_class(c: Class) -> bool {
    !matches!(c, Class::Proxy | Class::Global | Class::String | Class::Arguments | Class::Namespace)
        && c.element_size().is_none()
}

#[inline(always)]
pub(crate) fn elem_len_of(v: Value) -> Option<u32> {
    v.as_int32().and_then(|n| u32::try_from(n).ok())
}

enum OwnMeta {
    ArrayLength,
    Prop(Attrs),
}

impl HeapStore {
    /// Ensures `proto_obj` has a verified `ProtoId` encoded in its `Shape` and `PROTO_HOLDER` set
    /// in its header, returning its (possibly updated) `ShapeId` bits.
    /// Leaf instances keep `Root::proto = None` so all DOM element types share one monomorphic own shape,
    /// while verified prototypes encode `ProtoId(1)` for `null` or `ProtoId(ident + 2)` for an object
    /// prototype (so all 30+ HTML tag prototypes inheriting `HTMLElement.prototype` share ONE `p1_shape`).
    fn ensure_proto_shape(&self, proto_obj: Value, shapes: &mut sg_object::ShapeTable) -> Option<u32> {
        let word = self.heap.shape_of(proto_obj)?;
        let id = sg_object::ShapeId::from_bits(word as u32)?;
        if shapes.is_dictionary(id) || !class_of_word(word).is_some_and(is_ic_class) {
            return None;
        }
        self.heap.mark_proto_holder(proto_obj);
        if let Some(existing) = shapes.proto(id) {
            return (existing.0 != 0).then_some(id.to_bits());
        }
        let next = self.heap.read_slot(proto_obj, PROTO_SLOT)?;
        let pid = if next.kind() != sg_value::Kind::Object {
            sg_object::ProtoId(1)
        } else {
            let next_word = self.heap.shape_of(next)?;
            let ident = (next_word >> 40) as u32;
            let ident = if ident != 0 {
                if self.identity_wrapped.get() {
                    return None;
                }
                ident
            } else {
                if self.identity_wrapped.get() || self.identity.get() >= 0xFF_FFF0 {
                    self.identity_wrapped.set(true);
                    return None;
                }
                let next_ident = self.identity.get() + 1;
                self.identity.set(next_ident);
                self.heap.set_shape_of(next, next_word | (u64::from(next_ident) << 40));
                next_ident
            };
            sg_object::ProtoId(ident + 2)
        };
        let next_id = shapes.set_proto(id, Some(pid));
        let new_word = (word & !u64::from(u32::MAX)) | u64::from(next_id.to_bits());
        self.heap.set_shape_of(proto_obj, new_word);
        Some(next_id.to_bits())
    }

    #[inline]
    pub(crate) fn bump_shape_epoch_if_proto(&self, object: Value) {
        if self.heap.is_proto_holder(object) {
            self.meta.shape_epoch.set(self.meta.shape_epoch.get() + 1);
        }
    }

    pub(crate) fn set_proto_impl(&self, object: Value, proto: Value) {
        self.set_fixed(object, PROTO, proto);
        if self.heap.is_proto_holder(object) {
            if let Some(word) = self.heap.shape_of(object) {
                if let Some(id) = sg_object::ShapeId::from_bits(word as u32) {
                    let mut shapes = self.shapes.borrow_mut();
                    if shapes.proto(id).is_some() {
                        let next = shapes.set_proto(id, None);
                        let new_word = (word & !u64::from(u32::MAX)) | u64::from(next.to_bits());
                        self.heap.set_shape_of(object, new_word);
                    }
                }
            }
            self.meta.shape_epoch.set(self.meta.shape_epoch.get() + 1);
        }
    }

    #[inline]
    pub(crate) fn own_impl(&self, object: Value, key: Key) -> Option<Own<Value>> {
        let dense_index = match key {
            Key::Index(i) => Some(i),
            _ => None,
        };
        let mut is_global_name = false;
        let res = self.heap.read_object_prop(
            object,
            OVERFLOW_SLOT,
            ELEMENTS_SLOT,
            dense_index,
            Value::hole(),
            elem_len_of,
            |shape_word| {
                let class = class_of_word(shape_word);
                if class == Some(Class::Global) && matches!(key, Key::Name(_)) {
                    is_global_name = true;
                    return PropRead::None;
                }
                if class == Some(Class::Array) && key == names::LENGTH {
                    return PropRead::Pair(OwnMeta::ArrayLength, ARRAY_LENGTH_SLOT, ARRAY_LENGTH_WRITABLE_SLOT);
                }
                let Some(id) = sg_object::ShapeId::from_bits(shape_word as u32) else {
                    return PropRead::None;
                };
                let shapes = self.shapes.borrow();
                let Some(prop) = shapes.lookup(id, property_key(key)) else {
                    return PropRead::None;
                };
                let meta = OwnMeta::Prop(attrs(prop.attributes));
                if prop.attributes.contains(Attributes::ACCESSOR) {
                    match prop.slot.as_inline() {
                        Some(s) => PropRead::AccessorInline(meta, u32::from(s)),
                        None => match prop.slot.as_overflow() {
                            Some(s) => PropRead::AccessorOverflow(meta, s),
                            None => PropRead::None,
                        },
                    }
                } else {
                    match prop.slot.as_inline() {
                        Some(s) => PropRead::Inline(meta, u32::from(s)),
                        None => match prop.slot.as_overflow() {
                            Some(s) => PropRead::Overflow(meta, s),
                            None => PropRead::None,
                        },
                    }
                }
            },
        );
        match res {
            Some(PropReadResult::Dense(value)) => {
                Some(Own { attrs: Attrs::DATA, value, setter: Value::undefined() })
            }
            Some(PropReadResult::Prop(OwnMeta::ArrayLength, value, writable)) => {
                let attrs = if writable.as_bool() != Some(false) { Attrs::WRITABLE } else { Attrs::NONE };
                Some(Own { attrs, value, setter: Value::undefined() })
            }
            Some(PropReadResult::Prop(OwnMeta::Prop(attrs), value, setter)) => Some(Own { attrs, value, setter }),
            None if is_global_name => {
                let Key::Name(atom) = key else { return None };
                let realm = self.global_realm(object);
                if self.is_live_realm(realm) {
                    let number = *self.global_numbers.borrow().get(&atom)?;
                    return self.with_realm_globals(realm, |globals| {
                        let g = globals.get(number as usize)?;
                        g.present.then_some(Own { attrs: g.attrs, value: g.value, setter: g.setter })
                    })?;
                }
                let shapes = self.shapes.borrow();
                let own = self.with(object, |scope, object| object::get(scope, &shapes, object, property_key(key)))?;
                Some(Own { attrs: attrs(own.attributes), value: own.value, setter: own.setter })
            }
            None => None,
        }
    }

    #[inline]
    pub(crate) fn put_impl(&self, object: Value, key: Key, value: Value) {
        let dense_index = match key {
            Key::Index(i) => Some(i),
            _ => None,
        };
        let mut is_global_name = false;
        let wrote = self.heap.write_object_prop(
            object,
            OVERFLOW_SLOT,
            ELEMENTS_SLOT,
            dense_index,
            Value::hole(),
            value,
            elem_len_of,
            |shape_word| {
                if class_of_word(shape_word) == Some(Class::Global) && matches!(key, Key::Name(_)) {
                    is_global_name = true;
                    return PropWrite::None;
                }
                let id = sg_object::ShapeId::from_bits(shape_word as u32).expect("an object with a shape");
                let shapes = self.shapes.borrow();
                let prop = shapes.lookup(id, property_key(key)).expect("the object has the property");
                assert!(!prop.attributes.contains(Attributes::ACCESSOR), "a data property");
                match prop.slot.as_inline() {
                    Some(s) => PropWrite::Inline(u32::from(s)),
                    None => PropWrite::Overflow(prop.slot.as_overflow().expect("inline or overflow")),
                }
            },
        );
        if wrote {
            return;
        }
        if is_global_name {
            if let Key::Name(atom) = key {
                let realm = self.global_realm(object);
                if self.is_live_realm(realm) {
                    let number = self.global(atom) as usize;
                    let updated = self.with_realm_globals_mut(realm, |globals| {
                        if let Some(g) = globals.get_mut(number) {
                            g.value = value;
                            true
                        } else {
                            false
                        }
                    });
                    if updated == Some(true) {
                        self.note_young_global(realm, number as u32, value);
                    }
                    return;
                }
            }
        }
        let shapes = self.shapes.borrow();
        self.with(object, |scope, object| {
            let value = crate::handle(scope, value);
            object::put(scope, &shapes, object, property_key(key), value);
        });
    }

    pub(crate) fn with_elements_impl<R>(&self, object: Value, f: impl FnOnce(&[Value]) -> R) -> Option<R> {
        self.heap.lend_dense_elements(
            object,
            object::OBJECT_KIND,
            ELEMENTS_SLOT,
            elem_len_of,
            |raw| class_of_word(raw).is_some_and(Class::stores_its_indices),
            f,
        )
    }

    pub(crate) fn with_dense_arguments_impl<R>(&self, object: Value, f: impl FnOnce(&[Value]) -> R) -> Option<R> {
        if self.slot(object, 1).kind() != sg_value::Kind::Undefined {
            return None;
        }
        self.heap.lend_dense_elements(
            object,
            object::OBJECT_KIND,
            ELEMENTS_SLOT,
            elem_len_of,
            |raw| class_of_word(raw) == Some(Class::Arguments),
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
                self.heap.read_proto_if_shape(object, ic.shape, PROTO_SLOT, ic.p1_shape, ic.hops, ic.slot, ov, None)
            }
            IC_PROTO_GETTER => {
                let ov = (ic.flags & IC_FLAG_OVERFLOW != 0).then_some(OVERFLOW_SLOT);
                self.heap.read_proto_if_shape(object, ic.shape, PROTO_SLOT, ic.p1_shape, ic.hops, ic.slot, ov, Some(0))
            }
            IC_PROTO_SETTER => {
                let ov = (ic.flags & IC_FLAG_OVERFLOW != 0).then_some(OVERFLOW_SLOT);
                self.heap.read_proto_if_shape(object, ic.shape, PROTO_SLOT, ic.p1_shape, ic.hops, ic.slot, ov, Some(1))
            }
            IC_PROTO_MISSING => self
                .heap
                .check_proto_missing_if_shape(object, ic.shape, PROTO_SLOT, ic.p1_shape)
                .then_some(Value::undefined()),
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
                ic.to_shape,
                ic.slot,
                value,
                true,
            ),
            IC_TRANSITION_OVERFLOW => self.heap.transition_overflow_if_shape(
                object,
                ic.shape,
                OVERFLOW_SLOT,
                PROTO_SLOT,
                ic.p1_shape,
                ic.to_shape,
                ic.slot,
                value,
                true,
            ),
            _ => false,
        }
    }

    #[inline]
    pub(crate) fn ic_define_impl(&self, object: Value, ic: PropIc, value: Value) -> bool {
        match ic.kind {
            IC_OWN_INLINE => self.heap.write_slot_if_shape(object, ic.shape, ic.slot, value),
            IC_OWN_OVERFLOW => self.heap.write_overflow_if_shape(object, ic.shape, OVERFLOW_SLOT, ic.slot, value),
            IC_TRANSITION_INLINE => self.heap.transition_inline_if_shape(
                object,
                ic.shape,
                PROTO_SLOT,
                0,
                ic.to_shape,
                ic.slot,
                value,
                false,
            ),
            IC_TRANSITION_OVERFLOW => self.heap.transition_overflow_if_shape(
                object,
                ic.shape,
                OVERFLOW_SLOT,
                PROTO_SLOT,
                0,
                ic.to_shape,
                ic.slot,
                value,
                false,
            ),
            _ => false,
        }
    }

    pub(crate) fn ic_plan_get_impl(&self, object: Value, key: Key) -> Option<PropIc> {
        if object.kind() != sg_value::Kind::Object || matches!(key, Key::Index(_) | Key::Private(_)) {
            return None;
        }
        let shape_word = self.heap.shape_of(object)?;
        let shape_bits = shape_word as u32;
        let shape_id = sg_object::ShapeId::from_bits(shape_bits)?;
        let mut shapes = self.shapes.borrow_mut();
        if shapes.is_dictionary(shape_id) {
            return None;
        }
        let class = class_of_word(shape_word)?;
        if !is_ic_class(class) {
            return None;
        }
        if class == Class::Array && key == names::LENGTH {
            return Some(PropIc {
                shape: shape_bits,
                p1_shape: 0,
                to_shape: 0,
                slot: ARRAY_LENGTH_SLOT,
                kind: IC_ARRAY_LENGTH,
                flags: 0,
                hops: 0,
                _pad: 0,
            });
        }
        let pkey = property_key(key);
        if let Some(prop) = shapes.lookup(shape_id, pkey) {
            if prop.attributes.contains(Attributes::ACCESSOR) {
                let (slot, flags) = match prop.slot.as_inline() {
                    Some(s) => (u32::from(s), 0),
                    None => (prop.slot.as_overflow()?, IC_FLAG_OVERFLOW),
                };
                return Some(PropIc {
                    shape: shape_bits,
                    p1_shape: 0,
                    to_shape: 0,
                    slot,
                    kind: IC_PROTO_GETTER,
                    flags,
                    hops: 0,
                    _pad: 0,
                });
            }
            let flags = if prop.attributes.contains(Attributes::WRITABLE) { IC_FLAG_WRITABLE } else { 0 };
            return Some(match prop.slot.as_inline() {
                Some(slot) => PropIc {
                    shape: shape_bits,
                    p1_shape: 0,
                    to_shape: 0,
                    slot: u32::from(slot),
                    kind: IC_OWN_INLINE,
                    flags,
                    hops: 0,
                    _pad: 0,
                },
                None => PropIc {
                    shape: shape_bits,
                    p1_shape: 0,
                    to_shape: 0,
                    slot: prop.slot.as_overflow()?,
                    kind: IC_OWN_OVERFLOW,
                    flags,
                    hops: 0,
                    _pad: 0,
                },
            });
        }
        self.plan_proto_get(object, shape_bits, &mut shapes, pkey)
    }

    fn plan_proto_get(
        &self,
        object: Value,
        shape_bits: u32,
        shapes: &mut sg_object::ShapeTable,
        pkey: sg_object::PropertyKey,
    ) -> Option<PropIc> {
        let mut cur = object;
        let mut p1_shape = 0u32;
        for hops in 1..=MAX_PROTO_HOPS {
            let next = self.heap.read_slot(cur, PROTO_SLOT)?;
            if next.kind() != sg_value::Kind::Object {
                return (p1_shape != 0).then_some(PropIc {
                    shape: shape_bits,
                    p1_shape,
                    to_shape: 0,
                    slot: 0,
                    kind: IC_PROTO_MISSING,
                    flags: 0,
                    hops: 0,
                    _pad: 0,
                });
            }
            let next_bits = self.ensure_proto_shape(next, shapes)?;
            if hops == 1 {
                p1_shape = next_bits;
            }
            let next_id = sg_object::ShapeId::from_bits(next_bits)?;
            if let Some(prop) = shapes.lookup(next_id, pkey) {
                let (slot, flags) = match prop.slot.as_inline() {
                    Some(s) => (u32::from(s), 0),
                    None => (prop.slot.as_overflow()?, IC_FLAG_OVERFLOW),
                };
                let kind = if prop.attributes.contains(Attributes::ACCESSOR) {
                    IC_PROTO_GETTER
                } else {
                    IC_PROTO_DATA
                };
                return Some(PropIc {
                    shape: shape_bits,
                    p1_shape,
                    to_shape: 0,
                    slot,
                    kind,
                    flags,
                    hops,
                    _pad: 0,
                });
            }
            cur = next;
        }
        let tail = self.heap.read_slot(cur, PROTO_SLOT)?;
        (p1_shape != 0 && tail.kind() != sg_value::Kind::Object).then_some(PropIc {
            shape: shape_bits,
            p1_shape,
            to_shape: 0,
            slot: 0,
            kind: IC_PROTO_MISSING,
            flags: 0,
            hops: 0,
            _pad: 0,
        })
    }

    pub(crate) fn ic_plan_set_impl(&self, object: Value, from_shape: u32, key: Key) -> Option<PropIc> {
        if object.kind() != sg_value::Kind::Object || matches!(key, Key::Index(_) | Key::Private(_)) {
            return None;
        }
        let to_word = self.heap.shape_of(object)?;
        let to_bits = to_word as u32;
        let to_id = sg_object::ShapeId::from_bits(to_bits)?;
        let mut shapes = self.shapes.borrow_mut();
        if shapes.is_dictionary(to_id) {
            return None;
        }
        let class = class_of_word(to_word)?;
        if !is_ic_class(class) || (class == Class::Array && key == names::LENGTH) {
            return None;
        }
        let pkey = property_key(key);
        let Some(prop) = shapes.lookup(to_id, pkey) else {
            return (to_bits == from_shape)
                .then(|| self.plan_proto_setter(object, to_bits, &mut shapes, pkey))
                .flatten();
        };
        if prop.attributes.contains(Attributes::ACCESSOR) {
            if to_bits != from_shape {
                return None;
            }
            let (slot, flags) = match prop.slot.as_inline() {
                Some(s) => (u32::from(s), 0),
                None => (prop.slot.as_overflow()?, IC_FLAG_OVERFLOW),
            };
            return Some(PropIc {
                shape: to_bits,
                p1_shape: 0,
                to_shape: 0,
                slot,
                kind: IC_PROTO_SETTER,
                flags,
                hops: 0,
                _pad: 0,
            });
        }
        if !prop.attributes.contains(Attributes::WRITABLE) {
            return None;
        }
        if to_bits == from_shape {
            return Some(match prop.slot.as_inline() {
                Some(slot) => PropIc {
                    shape: to_bits,
                    p1_shape: 0,
                    to_shape: 0,
                    slot: u32::from(slot),
                    kind: IC_OWN_INLINE,
                    flags: IC_FLAG_WRITABLE,
                    hops: 0,
                    _pad: 0,
                },
                None => PropIc {
                    shape: to_bits,
                    p1_shape: 0,
                    to_shape: 0,
                    slot: prop.slot.as_overflow()?,
                    kind: IC_OWN_OVERFLOW,
                    flags: IC_FLAG_WRITABLE,
                    hops: 0,
                    _pad: 0,
                },
            });
        }
        if self.heap.is_proto_holder(object) {
            return None;
        }
        let (slot, kind) = match prop.slot.as_inline() {
            Some(s) => (u32::from(s), IC_TRANSITION_INLINE),
            None => (prop.slot.as_overflow()?, IC_TRANSITION_OVERFLOW),
        };
        let from_id = sg_object::ShapeId::from_bits(from_shape)?;
        if shapes.is_dictionary(from_id)
            || !shapes.is_extensible(from_id)
            || !Class::from_u8(shapes.class(from_id)).is_some_and(is_ic_class)
            || shapes.lookup(from_id, pkey).is_some()
            || shapes.property_count(to_id) != shapes.property_count(from_id) + 1
        {
            return None;
        }
        let p1_shape = self.plan_transition_protos(object, &mut shapes, pkey)?;
        Some(PropIc {
            shape: from_shape,
            p1_shape,
            to_shape: to_bits,
            slot,
            kind,
            flags: IC_FLAG_WRITABLE,
            hops: 0,
            _pad: 0,
        })
    }

    fn plan_transition_protos(
        &self,
        object: Value,
        shapes: &mut sg_object::ShapeTable,
        pkey: sg_object::PropertyKey,
    ) -> Option<u32> {
        let mut cur = object;
        let mut p1_shape = 0u32;
        for hops in 1..=MAX_PROTO_HOPS {
            let next = self.heap.read_slot(cur, PROTO_SLOT)?;
            if next.kind() != sg_value::Kind::Object {
                return Some(p1_shape);
            }
            let next_bits = self.ensure_proto_shape(next, shapes)?;
            if hops == 1 {
                p1_shape = next_bits;
            }
            let next_id = sg_object::ShapeId::from_bits(next_bits)?;
            if shapes.lookup(next_id, pkey).is_some() {
                return None;
            }
            cur = next;
        }
        let tail = self.heap.read_slot(cur, PROTO_SLOT)?;
        (tail.kind() != sg_value::Kind::Object).then_some(p1_shape)
    }

    fn plan_proto_setter(
        &self,
        object: Value,
        shape_bits: u32,
        shapes: &mut sg_object::ShapeTable,
        pkey: sg_object::PropertyKey,
    ) -> Option<PropIc> {
        let mut cur = object;
        let mut p1_shape = 0u32;
        for hops in 1..=MAX_PROTO_HOPS {
            let next = self.heap.read_slot(cur, PROTO_SLOT)?;
            if next.kind() != sg_value::Kind::Object {
                return None;
            }
            let next_bits = self.ensure_proto_shape(next, shapes)?;
            if hops == 1 {
                p1_shape = next_bits;
            }
            let next_id = sg_object::ShapeId::from_bits(next_bits)?;
            if let Some(prop) = shapes.lookup(next_id, pkey) {
                if !prop.attributes.contains(Attributes::ACCESSOR) {
                    return None;
                }
                let (slot, flags) = match prop.slot.as_inline() {
                    Some(s) => (u32::from(s), 0),
                    None => (prop.slot.as_overflow()?, IC_FLAG_OVERFLOW),
                };
                return Some(PropIc {
                    shape: shape_bits,
                    p1_shape,
                    to_shape: 0,
                    slot,
                    kind: IC_PROTO_SETTER,
                    flags,
                    hops,
                    _pad: 0,
                });
            }
            cur = next;
        }
        None
    }

    pub(crate) fn ic_plan_define_impl(&self, object: Value, from_shape: u32, key: Key) -> Option<PropIc> {
        if object.kind() != sg_value::Kind::Object || matches!(key, Key::Index(_) | Key::Private(_)) {
            return None;
        }
        let to_word = self.heap.shape_of(object)?;
        let to_bits = to_word as u32;
        let to_id = sg_object::ShapeId::from_bits(to_bits)?;
        let shapes = self.shapes.borrow();
        if shapes.is_dictionary(to_id) {
            return None;
        }
        let class = class_of_word(to_word)?;
        if !is_ic_class(class) || class == Class::Array {
            return None;
        }
        let pkey = property_key(key);
        let prop = shapes.lookup(to_id, pkey)?;
        if prop.attributes != Attributes::DATA {
            return None;
        }
        if to_bits == from_shape {
            let (slot, kind) = match prop.slot.as_inline() {
                Some(s) => (u32::from(s), IC_OWN_INLINE),
                None => (prop.slot.as_overflow()?, IC_OWN_OVERFLOW),
            };
            return Some(PropIc {
                shape: to_bits,
                p1_shape: 0,
                to_shape: 0,
                slot,
                kind,
                flags: IC_FLAG_WRITABLE,
                hops: 0,
                _pad: 0,
            });
        }
        if self.heap.is_proto_holder(object) {
            return None;
        }
        let from_id = sg_object::ShapeId::from_bits(from_shape)?;
        if shapes.is_dictionary(from_id)
            || !shapes.is_extensible(from_id)
            || !Class::from_u8(shapes.class(from_id)).is_some_and(|c| is_ic_class(c) && c != Class::Array)
            || shapes.lookup(from_id, pkey).is_some()
            || shapes.property_count(to_id) != shapes.property_count(from_id) + 1
        {
            return None;
        }
        let (slot, kind) = match prop.slot.as_inline() {
            Some(s) => (u32::from(s), IC_TRANSITION_INLINE),
            None => (prop.slot.as_overflow()?, IC_TRANSITION_OVERFLOW),
        };
        Some(PropIc {
            shape: from_shape,
            p1_shape: 0,
            to_shape: to_bits,
            slot,
            kind,
            flags: IC_FLAG_WRITABLE,
            hops: 0,
            _pad: 0,
        })
    }

    #[inline]
    pub(crate) fn ic_get_elem_impl(&self, object: Value, index: u32) -> Option<Value> {
        self.heap.read_dense_element(
            object,
            object::OBJECT_KIND,
            ELEMENTS_SLOT,
            index,
            Value::hole(),
            elem_len_of,
            |raw| matches!(class_of_word(raw), Some(Class::Array | Class::Ordinary)),
        )
    }

    #[inline]
    pub(crate) fn ic_set_elem_impl(&self, object: Value, index: u32, value: Value) -> bool {
        self.heap.write_dense_element(
            object,
            object::OBJECT_KIND,
            ELEMENTS_SLOT,
            index,
            value,
            Value::hole(),
            elem_len_of,
            |raw| matches!(class_of_word(raw), Some(Class::Array | Class::Ordinary)),
        )
    }

    pub(crate) fn ic_plan_elem_impl(&self, object: Value) -> Option<PropIc> {
        if object.kind() != sg_value::Kind::Object {
            return None;
        }
        let shape_word = self.heap.shape_of(object)?;
        let class = class_of_word(shape_word)?;
        let kind = match class {
            Class::Array | Class::Ordinary => IC_ELEM_DENSE,
            // A bigint is made for each read, which may collect.
            _ if class.element_size().is_some() && !class.is_bigint_typed() => IC_ELEM_TYPED,
            _ => return None,
        };
        Some(PropIc {
            shape: shape_word as u32,
            p1_shape: 0,
            to_shape: 0,
            slot: 0,
            kind,
            flags: 0,
            hops: 0,
            _pad: 0,
        })
    }

    #[inline(always)]
    pub(crate) fn script_function_tag_impl(&self, realm: u32) -> u32 {
        pack_tag(SCRIPT, realm) as u32
    }

    #[inline]
    pub(crate) fn ic_get_keyed_impl(&self, object: Value, key: Value, ic: PropIc) -> Option<Value> {
        if key.kind() != sg_value::Kind::String {
            return None;
        }
        let k_word = self.heap.shape_of(key)?;
        if k_word as u32 != ic.to_shape || (k_word >> 32) as u32 != ic.p1_shape {
            return None;
        }
        match ic.kind {
            IC_KEYED_OWN_INLINE => self.heap.read_slot_if_shape(object, ic.shape, ic.slot),
            IC_KEYED_OWN_OVERFLOW => self.heap.read_overflow_if_shape(object, ic.shape, OVERFLOW_SLOT, ic.slot),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn ic_set_keyed_impl(&self, object: Value, key: Value, ic: PropIc, value: Value) -> bool {
        if ic.flags & IC_FLAG_WRITABLE == 0 || key.kind() != sg_value::Kind::String {
            return false;
        }
        let Some(k_word) = self.heap.shape_of(key) else { return false };
        if k_word as u32 != ic.to_shape || (k_word >> 32) as u32 != ic.p1_shape {
            return false;
        }
        match ic.kind {
            IC_KEYED_OWN_INLINE => self.heap.write_slot_if_shape(object, ic.shape, ic.slot, value),
            IC_KEYED_OWN_OVERFLOW => self.heap.write_overflow_if_shape(object, ic.shape, OVERFLOW_SLOT, ic.slot, value),
            _ => false,
        }
    }

    fn ic_plan_keyed_own(&self, object: Value, key: Value, require_writable: bool) -> Option<PropIc> {
        if object.kind() != sg_value::Kind::Object || key.kind() != sg_value::Kind::String {
            return None;
        }
        let k_word = self.heap.shape_of(key)?;
        let k_hi = (k_word >> 32) as u32;
        if (k_hi & 3) != 1 || u64::from(k_hi >> 2) != self.meta.atom_epoch.get() {
            return None;
        }
        let atom = k_word as u32;
        let shape_word = self.heap.shape_of(object)?;
        let shape_bits = shape_word as u32;
        let shape_id = sg_object::ShapeId::from_bits(shape_bits)?;
        let shapes = self.shapes.borrow();
        if shapes.is_dictionary(shape_id) {
            return None;
        }
        let class = class_of_word(shape_word)?;
        if !is_ic_class(class) || (class == Class::Array && Key::Name(atom) == names::LENGTH) {
            return None;
        }
        let prop = shapes.lookup(shape_id, property_key(Key::Name(atom)))?;
        if prop.attributes.contains(Attributes::ACCESSOR) {
            return None;
        }
        let writable = prop.attributes.contains(Attributes::WRITABLE);
        if require_writable && !writable {
            return None;
        }
        let flags = if writable { IC_FLAG_WRITABLE } else { 0 };
        let (slot, kind) = match prop.slot.as_inline() {
            Some(s) => (u32::from(s), IC_KEYED_OWN_INLINE),
            None => (prop.slot.as_overflow()?, IC_KEYED_OWN_OVERFLOW),
        };
        Some(PropIc {
            shape: shape_bits,
            p1_shape: k_hi,
            to_shape: atom,
            slot,
            kind,
            flags,
            hops: 0,
            _pad: 0,
        })
    }

    pub(crate) fn ic_plan_keyed_get_impl(&self, object: Value, key: Value) -> Option<PropIc> {
        self.ic_plan_keyed_own(object, key, false)
    }

    pub(crate) fn ic_plan_keyed_set_impl(&self, object: Value, key: Value) -> Option<PropIc> {
        self.ic_plan_keyed_own(object, key, true)
    }

    pub(crate) fn own_for_in_keys_impl(&self, object: Value, out: &mut Vec<(Key, bool)>) -> bool {
        let Some(shape_word) = self.heap.shape_of(object) else { return false };
        let Some(class) = class_of_word(shape_word) else { return false };
        if matches!(class, Class::Proxy | Class::String | Class::Global | Class::Namespace)
            || class.element_size().is_some()
        {
            return false;
        }
        let mut keys = Vec::new();
        {
            let shapes = self.shapes.borrow();
            self.with(object, |scope, obj| object::own_for_in_keys(scope, &shapes, obj, &mut keys));
        }
        self.count_walked(keys.len() as u64);
        if class == Class::Array {
            let indices = keys.iter().take_while(|(k, _)| k.as_index().is_some()).count();
            out.extend(keys[..indices].iter().map(|&(k, e)| (vm_key(k), e)));
            out.push((names::LENGTH, false));
            out.extend(keys[indices..].iter().map(|&(k, e)| (vm_key(k), e)));
        } else {
            out.extend(keys.into_iter().map(|(k, e)| (vm_key(k), e)));
        }
        true
    }

    /// Whether `object` has no dense element, not even a hole. Anything unreadable counts as having one.
    fn has_no_dense_elements(&self, object: Value) -> bool {
        match self.heap.read_slot(object, ELEMENTS_SLOT) {
            None => true,
            Some(elems) if elems.kind() != sg_value::Kind::Object => true,
            Some(elems) => self.heap.read_slot(elems, 0).and_then(elem_len_of).unwrap_or(1) == 0,
        }
    }

    /// Verifies that `obj` is an extensible non-dictionary `Class::Array` whose prototype chain
    /// has no index properties or dictionaries, caching the verified prototype identity per `shape_epoch`.
    #[inline]
    fn ensure_clean_array_fast(&self, obj: Value, shape_word: u64) -> bool {
        let Some(proto) = self.heap.read_slot(obj, PROTO_SLOT) else { return false };
        let epoch_key = self.meta.shape_epoch.get().wrapping_add(1);
        if epoch_key != 0 && !self.identity_wrapped.get() && self.meta.clean_array_proto_epoch.get() == epoch_key && proto.kind() == sg_value::Kind::Object {
            if let Some(pw) = self.heap.shape_of(proto) {
                let ident = (pw >> 40) as u32;
                if ident != 0 && ident == self.meta.clean_array_proto_ident.get() {
                    if (shape_word as u32) == self.meta.clean_array_shape.get() {
                        return true;
                    }
                    let shapes = self.shapes.borrow();
                    let Some(id) = sg_object::ShapeId::from_bits(shape_word as u32) else { return false };
                    return !shapes.is_dictionary(id) && shapes.is_extensible(id);
                }
            }
        }
        self.verify_and_cache_clean_array(shape_word, proto, epoch_key)
    }

    #[cold]
    #[inline(never)]
    fn verify_and_cache_clean_array(&self, shape_word: u64, proto: Value, epoch_key: u64) -> bool {
        {
            let shapes = self.shapes.borrow();
            let Some(id) = sg_object::ShapeId::from_bits(shape_word as u32) else { return false };
            if shapes.is_dictionary(id) || !shapes.is_extensible(id) {
                return false;
            }
            let mut cur = proto;
            while cur.kind() == sg_value::Kind::Object {
                let Some(cw) = self.heap.shape_of(cur) else { return false };
                if !class_of_word(cw).is_some_and(Class::stores_its_indices) {
                    return false;
                }
                let Some(cid) = sg_object::ShapeId::from_bits(cw as u32) else { return false };
                if shapes.is_dictionary(cid) || !self.has_no_dense_elements(cur) {
                    return false;
                }
                self.heap.mark_proto_holder(cur);
                cur = self.heap.read_slot(cur, PROTO_SLOT).unwrap_or(Value::null());
            }
        }
        if epoch_key != 0 && proto.kind() == sg_value::Kind::Object {
            if let Some(pw) = self.heap.shape_of(proto) {
                let mut ident = (pw >> 40) as u32;
                if ident == 0 && !self.identity_wrapped.get() {
                    if self.identity.get() < 0xFF_FFF0 {
                        let next_ident = self.identity.get() + 1;
                        self.identity.set(next_ident);
                        self.heap.set_shape_of(proto, pw | (u64::from(next_ident) << 40));
                        ident = next_ident;
                    } else {
                        self.identity_wrapped.set(true);
                    }
                }
                if ident != 0 && !self.identity_wrapped.get() {
                    self.meta.clean_array_proto_epoch.set(epoch_key);
                    self.meta.clean_array_proto_ident.set(ident);
                    self.meta.clean_array_shape.set(shape_word as u32);
                }
            }
        }
        true
    }

    /// Fast in-capacity append for `arr[arr.length] = val` on a clean dense `Class::Array`.
    #[inline]
    pub(crate) fn ic_append_elem_impl(&self, obj: Value, index: u32, val: Value) -> bool {
        if index >= (i32::MAX as u32) - 1 || obj.kind() != sg_value::Kind::Object {
            return false;
        }
        // A primitive's header word is no shape and may read as any class, so the kind is asked first.
        let Some(shape_word) = self.heap.shape_of(obj) else { return false };
        if class_of_word(shape_word) != Some(Class::Array) {
            return false;
        }
        if index != self.length(obj) || !self.length_writable(obj) {
            return false;
        }
        if !self.ensure_clean_array_fast(obj, shape_word) {
            return false;
        }
        if !self
            .heap
            .append_dense_element(obj, ELEMENTS_SLOT, index, val, elem_len_of, elem_len_of, Value::int32)
        {
            return false;
        }
        self.set_fixed(obj, A, Value::int32((index + 1) as i32));
        self.bump_shape_epoch_if_proto(obj);
        true
    }

    /// Fast single-element `Array.prototype.push` on a clean dense `Class::Array`; returns `Some(new_len)`.
    #[inline]
    pub(crate) fn push_element_impl(
        &self,
        object: &Cell<Value>,
        value: &Cell<Value>,
    ) -> Result<Option<u32>, OutOfMemory> {
        let obj = object.get();
        let val = value.get();
        if obj.kind() != sg_value::Kind::Object {
            return Ok(None);
        }
        let Some(shape_word) = self.heap.shape_of(obj) else { return Ok(None) };
        if class_of_word(shape_word) != Some(Class::Array) {
            return Ok(None);
        }
        let arr_len = self.length(obj);
        if arr_len >= (i32::MAX as u32) - 1 || !self.length_writable(obj) {
            return Ok(None);
        }
        if !self.ensure_clean_array_fast(obj, shape_word) {
            return Ok(None);
        }
        if self
            .heap
            .append_dense_element(obj, ELEMENTS_SLOT, arr_len, val, elem_len_of, elem_len_of, Value::int32)
        {
            let new_len = arr_len + 1;
            self.set_fixed(obj, A, Value::int32(new_len as i32));
            self.bump_shape_epoch_if_proto(obj);
            return Ok(Some(new_len));
        }
        let added = {
            let scope = self.heap.scope();
            let target = handle(&scope, object.get());
            let v = handle(&scope, value.get());
            let shapes = self.shapes.borrow();
            object::add_element(&scope, &shapes, target, arr_len, v).map_err(oom)?
        };
        if added {
            let new_len = arr_len + 1;
            let live = object.get();
            self.set_fixed(live, A, Value::int32(new_len as i32));
            self.bump_shape_epoch_if_proto(live);
            return Ok(Some(new_len));
        }
        Ok(None)
    }

    /// Fast `Array.prototype.pop` on a dense non-dictionary `Class::Array` with writable `length`.
    #[inline]
    pub(crate) fn pop_element_impl(&self, object: &Cell<Value>) -> Option<Value> {
        let obj = object.get();
        if obj.kind() != sg_value::Kind::Object {
            return None;
        }
        let shape_word = self.heap.shape_of(obj)?;
        if class_of_word(shape_word) != Some(Class::Array) || !self.length_writable(obj) {
            return None;
        }
        let epoch_key = self.meta.shape_epoch.get().wrapping_add(1);
        if !(epoch_key != 0
            && self.meta.clean_array_proto_epoch.get() == epoch_key
            && (shape_word as u32) == self.meta.clean_array_shape.get())
        {
            let id = sg_object::ShapeId::from_bits(shape_word as u32)?;
            if self.shapes.borrow().is_dictionary(id) {
                return None;
            }
        }
        let arr_len = self.length(obj);
        if arr_len == 0 {
            return Some(Value::undefined());
        }
        let new_len = arr_len - 1;
        let val = self.heap.pop_dense_element(
            obj,
            ELEMENTS_SLOT,
            new_len,
            Value::hole(),
            elem_len_of,
            elem_len_of,
            Value::int32,
        )?;
        self.set_fixed(obj, A, Value::number(f64::from(new_len)));
        self.bump_shape_epoch_if_proto(obj);
        Some(val)
    }

    /// Fast-path `Store::put_element`: overwrites an existing dense element or appends/fills a dense element on an
    /// extensible `Class::Array` whose prototype chain has no index properties, updating `length` without a full
    /// property lookup or prototype-chain walk.
    #[inline]
    pub(crate) fn put_element_impl(
        &self,
        object: &Cell<Value>,
        index: u32,
        value: &Cell<Value>,
    ) -> Result<bool, OutOfMemory> {
        let obj = object.get();
        let val = value.get();
        if self.ic_set_elem_impl(obj, index, val) {
            return Ok(true);
        }
        if index >= (i32::MAX as u32) - 1 || obj.kind() != sg_value::Kind::Object {
            return Ok(false);
        }
        let Some(shape_word) = self.heap.shape_of(obj) else { return Ok(false) };
        if class_of_word(shape_word) != Some(Class::Array) {
            return Ok(false);
        }
        let arr_len = self.length(obj);
        if index > arr_len || (index == arr_len && !self.length_writable(obj)) {
            return Ok(false);
        }
        if !self.ensure_clean_array_fast(obj, shape_word) {
            return Ok(false);
        }
        if self.heap.append_dense_element(obj, ELEMENTS_SLOT, index, val, elem_len_of, elem_len_of, Value::int32) {
            if index == arr_len {
                self.set_fixed(obj, A, Value::int32((index + 1) as i32));
            }
            self.bump_shape_epoch_if_proto(obj);
            return Ok(true);
        }
        let added = {
            let scope = self.heap.scope();
            let target = handle(&scope, object.get());
            let v = handle(&scope, value.get());
            let shapes = self.shapes.borrow();
            object::add_element(&scope, &shapes, target, index, v).map_err(oom)?
        };
        if added {
            let live = object.get();
            if index == arr_len {
                self.set_fixed(live, A, Value::int32((index + 1) as i32));
            }
            self.bump_shape_epoch_if_proto(live);
        }
        Ok(added)
    }
}

#[cfg(test)]
mod clean_prototype_tests {
    use crate::HeapStore;
    use sg_vm::Vm;

    /// The epoch remembered after a second run of appends: `Array.prototype` has an identity from the first run.
    fn remembered_again(wrapped: bool) -> u64 {
        let vm = Vm::new(HeapStore::new(1 << 16, 0)).expect("vm");
        sg_builtins::install(&vm).expect("builtins");
        let source = "var a = []; for (var i = 0; i < 8; i++) a[i] = i;";
        let script = vm.load(&sg_bytecode::compile(source, 1 << 20).expect("compile")).expect("load");
        vm.run(script).expect("run");
        assert_ne!(vm.scope().store().meta.clean_array_proto_epoch.get(), 0);
        vm.scope().store().meta.clean_array_proto_epoch.set(0);
        vm.scope().store().identity_wrapped.set(wrapped);
        vm.run(script).expect("run");
        let epoch = vm.scope().store().meta.clean_array_proto_epoch.get();
        epoch
    }

    #[test]
    fn no_prototype_is_remembered_once_identities_have_wrapped() {
        assert_ne!(remembered_again(false), 0);
        assert_eq!(remembered_again(true), 0);
    }
}
