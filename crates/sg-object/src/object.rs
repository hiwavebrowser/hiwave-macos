//! Ordinary objects on the heap: the shape in the header, the values in slots.

use crate::prototypes::{Prototypes, Record};
use crate::realm::Realm;
use crate::CLASS_ARRAY;
use crate::{
    Attributes, Found, Lookup, Property, PropertyKey, ProtoId, Root, ShapeId, ShapeTable, SlotIndex, StoreLookup,
    ValidityCell,
};
use sg_heap::{Heap, Local, OutOfMemory, Scope, OBJECT};
use sg_value::Value;
use std::cell::{Cell, Ref, RefCell};
use std::collections::HashSet;

/// The heap kind of an object that has a shape.
pub const KIND_OBJECT: u16 = OBJECT;
/// The heap kind of an overflow array: slots and nothing else. Script never sees one.
pub const KIND_STORE: u16 = OBJECT | 1;

/// Why a property was not defined. The object is as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefineError {
    OutOfMemory,
    /// The key is new and the object takes no new keys, or it is an index at or past the length of an array
    /// whose length cannot change.
    NotExtensible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deleted {
    Absent,
    Removed,
}

/// The objects of one heap and their shapes. Using it with an object of another heap panics or gives nonsense;
/// it cannot touch memory, since every access goes through the heap's handles.
#[derive(Default)]
pub struct Objects {
    pub(crate) shapes: RefCell<ShapeTable>,
    pub(crate) prototypes: RefCell<Prototypes>,
    /// Whether an object that is a prototype has ever had an element; see `any_prototype_has_elements`.
    pub(crate) prototype_elements: Cell<bool>,
    pub(crate) realm: RefCell<Realm>,
}

/// Where the heap keeps an object's parts: the overflow array, the elements, then the inline slots.
const OVERFLOW: u32 = 0;
const FIRST_INLINE: u32 = 2;
/// The shape id is the low half of the object's shape word; the high half is kept for the elements kind.
const SHAPE_BITS: u64 = 0xFFFF_FFFF;

impl Objects {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn shapes(&self) -> Ref<'_, ShapeTable> {
        self.shapes.borrow()
    }

    /// A new object with no properties. `root.proto` is a number from `as_prototype`, which is good for as long
    /// as that object is alive: ask for it when it is needed and do not keep it. Panics if the prototype is gone,
    /// and for the class of arrays.
    pub fn create<'s>(&self, scope: &'s Scope<Value>, root: Root) -> Result<Local<'s>, OutOfMemory> {
        assert!(root.class != CLASS_ARRAY, "an array is made by create_array");
        self.create_with(scope, root)
    }

    pub(crate) fn create_with<'s>(&self, scope: &'s Scope<Value>, root: Root) -> Result<Local<'s>, OutOfMemory> {
        if let Some(proto) = root.proto {
            self.prototypes.borrow().get(proto);
        }
        let shape = self.shapes.borrow_mut().root(root);
        let object = scope.alloc(KIND_OBJECT, FIRST_INLINE + u32::from(root.inline_slots))?;
        scope.set_meta(object, u64::from(shape.to_bits()));
        Ok(object)
    }

    /// The object's shape; panics if the handle does not hold an object made by `create`.
    pub fn shape(&self, scope: &Scope<Value>, object: Local) -> ShapeId {
        assert_eq!(scope.kind(object), KIND_OBJECT, "not an object with a shape");
        ShapeId::from_bits(scope.meta(object) as u32).expect("an object has a shape")
    }

    pub(crate) fn set_shape(&self, scope: &Scope<Value>, object: Local, shape: ShapeId) {
        scope.set_meta(object, scope.meta(object) & !SHAPE_BITS | u64::from(shape.to_bits()));
    }

    /// Calls `f` with the heap object and the slot in it where `slot` of the shape is stored.
    fn with_slot<R>(
        &self,
        scope: &Scope<Value>,
        object: Local,
        slot: SlotIndex,
        f: impl FnOnce(&Scope<Value>, Local, u32) -> R,
    ) -> R {
        match (slot.as_inline(), slot.as_overflow()) {
            (Some(inline), _) => f(scope, object, FIRST_INLINE + u32::from(inline)),
            (None, Some(index)) => {
                let inner = scope.child();
                let array = inner.load(object, OVERFLOW);
                f(&inner, array, index)
            }
            (None, None) => unreachable!("a slot is inline or in the overflow array"),
        }
    }

    /// The value in a slot of the object's shape. This is what a cache hit does: no lookup.
    pub fn load<'s>(&self, scope: &'s Scope<Value>, object: Local, slot: SlotIndex) -> Local<'s> {
        let to = scope.immediate(Value::undefined());
        self.with_slot(scope, object, slot, |scope, holder, index| scope.load_into(to, holder, index));
        to
    }

    /// Writes a slot of the object's shape. Never allocates.
    pub fn store(&self, scope: &Scope<Value>, object: Local, slot: SlotIndex, value: Local) {
        self.with_slot(scope, object, slot, |scope, holder, index| scope.store(holder, index, value));
    }

    /// An own property's value and attributes.
    pub fn get_own<'s>(
        &self,
        scope: &'s Scope<Value>,
        object: Local,
        key: PropertyKey,
    ) -> Option<(Local<'s>, Attributes)> {
        let property = self.shapes.borrow().lookup(self.shape(scope, object), key)?;
        Some((self.load(scope, object, property.slot), property.attributes))
    }

    /// Adds an own property, or gives an existing one this value and these attributes. It does not ask whether the
    /// old attributes allow that: the caller does. Allocates only when the overflow array must grow. Panics for
    /// an array index, which is an element.
    pub fn define_own(
        &self,
        scope: &Scope<Value>,
        object: Local,
        key: PropertyKey,
        attributes: Attributes,
        value: Local,
    ) -> Result<Property, DefineError> {
        let shape = self.shape(scope, object);
        let mut shapes = self.shapes.borrow_mut();
        // A new key, or new attributes, can change what a lookup through this object finds.
        let mut changed = true;
        let (to, slot) = match shapes.lookup(shape, key) {
            Some(property) => {
                changed = property.attributes != attributes;
                (shapes.reconfigure(shape, key, attributes), property.slot)
            }
            None if !shapes.is_extensible(shape) => return Err(DefineError::NotExtensible),
            None => {
                // Too many keys for a shape: the object gets a dictionary of its own, which has no limit.
                let added = shapes.add(shape, key, attributes).unwrap_or_else(|| {
                    let dictionary = shapes.to_dictionary(shape);
                    shapes.add(dictionary, key, attributes).expect("a dictionary takes any number of keys")
                });
                let capacity = shapes.overflow_capacity(added.to);
                if let Some(index) = added.slot.as_overflow() {
                    if self.reserve(scope, object, index, capacity).is_err() {
                        // The object keeps the shape it had. If that is a dictionary, the key is already in it.
                        if added.to == shape {
                            shapes.remove(shape, key);
                        }
                        return Err(DefineError::OutOfMemory);
                    }
                }
                (added.to, added.slot)
            }
        };
        self.touched(&shapes, to, changed);
        self.global_changed(&shapes, to, key);
        drop(shapes);
        self.store(scope, object, slot, value);
        self.set_shape(scope, object, to);
        Ok(Property { slot, attributes })
    }

    /// Makes sure the overflow array has slot `index`, replacing it by one of `capacity` slots if it does not.
    /// An array that a deleted key left longer than the shape needs is kept.
    fn reserve(&self, scope: &Scope<Value>, object: Local, index: u32, capacity: u32) -> Result<(), OutOfMemory> {
        let have = self.overflow_len(scope, object);
        if index < have {
            return Ok(());
        }
        let inner = scope.child();
        let (old, value) = (inner.load(object, OVERFLOW), inner.immediate(Value::undefined()));
        let new = inner.alloc(KIND_STORE, capacity)?;
        for i in 0..have {
            inner.load_into(value, old, i);
            inner.store(new, i, value);
        }
        inner.store(object, OVERFLOW, new);
        Ok(())
    }

    /// Removes an own property and lets go of its value. It does not ask whether the property is configurable.
    /// Never allocates on the heap.
    pub fn delete_own(&self, scope: &Scope<Value>, object: Local, key: PropertyKey) -> Deleted {
        let shape = self.shape(scope, object);
        let mut shapes = self.shapes.borrow_mut();
        let Some(property) = shapes.lookup(shape, key) else { return Deleted::Absent };
        // Only the newest key comes off a shape. For any other the object gets a dictionary of its own.
        let to = shapes.remove(shape, key).unwrap_or_else(|| {
            let dictionary = shapes.to_dictionary(shape);
            shapes.remove(dictionary, key).expect("a dictionary gives up any key")
        });
        self.touched(&shapes, to, true);
        self.global_changed(&shapes, to, key);
        drop(shapes);
        self.with_slot(scope, object, property.slot, |scope, holder, index| {
            scope.store_immediate(holder, index, Value::undefined())
        });
        self.set_shape(scope, object, to);
        Deleted::Removed
    }

    /// The own keys in the order they were added.
    pub fn own_keys(&self, scope: &Scope<Value>, object: Local) -> Vec<(PropertyKey, Attributes)> {
        let shapes = self.shapes.borrow();
        shapes.properties(self.shape(scope, object)).map(|(key, property)| (key, property.attributes)).collect()
    }

    /// If the object with shape `shape` is a prototype and `changed`, kills the cells that covered it.
    pub(crate) fn touched(&self, shapes: &ShapeTable, shape: ShapeId, changed: bool) {
        if let (true, Some(record)) = (changed, shapes.prototype_record(shape)) {
            self.prototypes.borrow_mut().invalidate(record);
        }
    }

    /// Gives the object another prototype; see `create` for how long the number is good. `false`, and nothing
    /// changes, if the object would become its own ancestor.
    pub fn set_proto(&self, scope: &Scope<Value>, object: Local, proto: Option<ProtoId>) -> bool {
        let shape = self.shape(scope, object);
        let mut shapes = self.shapes.borrow_mut();
        let mut prototypes = self.prototypes.borrow_mut();
        if shapes.proto(shape) == proto {
            return true;
        }
        // Only a prototype can be above anything.
        let own = shapes.prototype_record(shape);
        if let (Some(own), Some(proto)) = (own, proto) {
            if prototypes.is_on_chain(proto, own) {
                return false;
            }
        }
        if let Some(proto) = proto {
            prototypes.get(proto);
        }
        let to = shapes.set_proto(shape, proto);
        if let Some(own) = own {
            prototypes.set_parent(own, proto);
        }
        drop(shapes);
        self.set_shape(scope, object, to);
        true
    }

    pub fn prevent_extensions(&self, scope: &Scope<Value>, object: Local) {
        let to = self.shapes.borrow_mut().prevent_extensions(self.shape(scope, object));
        self.set_shape(scope, object, to);
    }

    /// The object's number as a prototype, giving it one if it has none. The object becomes a dictionary: its
    /// shape is its own from now on, and its number goes in the shapes of the objects made from it.
    pub fn as_prototype(&self, scope: &Scope<Value>, object: Local) -> ProtoId {
        let shape = self.shape(scope, object);
        let mut shapes = self.shapes.borrow_mut();
        if let Some(record) = shapes.prototype_record(shape) {
            return record;
        }
        if self.elements_len(scope, object) > 0 {
            self.prototype_elements.set(true);
        }
        let dictionary = shapes.to_dictionary(shape);
        let parent = shapes.proto(dictionary);
        let record = self.prototypes.borrow_mut().insert(scope.weak_global(object), dictionary, parent);
        shapes.set_prototype_record(dictionary, record);
        drop(shapes);
        self.set_shape(scope, object, dictionary);
        record
    }

    /// The prototype with this number; panics if it has been collected.
    pub fn holder<'s>(&self, scope: &'s Scope<Value>, holder: ProtoId) -> Local<'s> {
        scope.local(&self.prototypes.borrow().get(holder).object)
    }

    pub fn prototype_of<'s>(&self, scope: &'s Scope<Value>, object: Local) -> Option<Local<'s>> {
        let proto = self.shapes.borrow().proto(self.shape(scope, object))?;
        Some(self.holder(scope, proto))
    }

    /// As `load`, from a prototype. This is what a cache hit on `Lookup::Proto` does.
    pub fn load_from<'s>(&self, scope: &'s Scope<Value>, holder: ProtoId, slot: SlotIndex) -> Local<'s> {
        let to = scope.immediate(Value::undefined());
        let inner = scope.child();
        let object = self.holder(&inner, holder);
        self.with_slot(&inner, object, slot, |scope, holder, index| scope.load_into(to, holder, index));
        drop(inner);
        to
    }

    pub fn is_valid(&self, cell: ValidityCell) -> bool {
        self.prototypes.borrow().is_valid(cell)
    }

    /// Cells that were given out and then killed by a change to their chain.
    pub fn invalidations(&self) -> u64 {
        self.prototypes.borrow().invalidations
    }

    /// Prototypes that have a number.
    pub fn prototypes(&self) -> usize {
        self.prototypes.borrow().len()
    }

    /// The nearest prototype at or above `from` that has `key`.
    fn find(
        shapes: &ShapeTable,
        prototypes: &Prototypes,
        from: Option<ProtoId>,
        key: PropertyKey,
    ) -> Option<(ProtoId, Property)> {
        let mut at = from;
        while let Some(id) = at {
            if let Some(property) = shapes.lookup(prototypes.get(id).shape, key) {
                return Some((id, property));
            }
            at = prototypes.parent(id);
        }
        None
    }

    /// Where `key` is read from, on the object or its prototypes, and what a cache may keep of that. Never
    /// allocates, never calls a getter. An array index is an element: `Uncacheable` here.
    pub fn lookup_get(&self, scope: &Scope<Value>, object: Local, key: PropertyKey) -> Lookup {
        let shape = self.shape(scope, object);
        let shapes = self.shapes.borrow();
        let mut prototypes = self.prototypes.borrow_mut();
        if key.as_index().is_some() {
            return Lookup::Uncacheable;
        }
        let is_accessor = |property: Property| property.attributes.contains(Attributes::ACCESSOR);
        // What stands for the chain, and where the walk starts.
        let first = if shapes.is_dictionary(shape) {
            // A dictionary's shape says nothing about its keys. If the object is a prototype its own cell does,
            // so the walk starts at the object itself.
            let Some(record) = shapes.prototype_record(shape) else { return Lookup::Uncacheable };
            record
        } else {
            if let Some(property) = shapes.lookup(shape, key) {
                return match is_accessor(property) {
                    true => Lookup::Getter { holder: None, slot: property.slot, cell: None },
                    false => Lookup::Own { slot: property.slot },
                };
            }
            let Some(first) = shapes.proto(shape) else { return Lookup::Absent { cell: None } };
            first
        };
        Self::lookup_above(&shapes, &mut prototypes, first, key)
    }

    /// Where `key` is read from at or above the prototype `first`, under that prototype's cell.
    pub(crate) fn lookup_above(
        shapes: &ShapeTable,
        prototypes: &mut Prototypes,
        first: ProtoId,
        key: PropertyKey,
    ) -> Lookup {
        let Some(cell) = prototypes.cell(first) else { return Lookup::Uncacheable };
        match Self::find(shapes, prototypes, Some(first), key) {
            None => Lookup::Absent { cell: Some(cell) },
            Some((holder, property)) if property.attributes.contains(Attributes::ACCESSOR) => {
                Lookup::Getter { holder: Some(holder), slot: property.slot, cell: Some(cell) }
            }
            Some((holder, property)) => Lookup::Proto { holder, slot: property.slot, cell },
        }
    }

    /// What a store to `key` does. For `Add` it makes the shape the object will get, and nothing else changes.
    pub fn lookup_set(&self, scope: &Scope<Value>, object: Local, key: PropertyKey) -> StoreLookup {
        let shape = self.shape(scope, object);
        let mut shapes = self.shapes.borrow_mut();
        let mut prototypes = self.prototypes.borrow_mut();
        if key.as_index().is_some() || shapes.is_dictionary(shape) {
            return StoreLookup::Uncacheable;
        }
        // A store to an array's length does more than fill a slot.
        if shapes.class(shape) == CLASS_ARRAY && self.realm.borrow().length_key == Some(key) {
            return StoreLookup::Uncacheable;
        }
        let is_accessor = |property: Property| property.attributes.contains(Attributes::ACCESSOR);
        let is_writable = |property: Property| property.attributes.contains(Attributes::WRITABLE);
        if let Some(property) = shapes.lookup(shape, key) {
            return match (is_accessor(property), is_writable(property)) {
                (true, _) => StoreLookup::Setter { holder: None, slot: property.slot, cell: None },
                (false, true) => StoreLookup::Own { slot: property.slot },
                (false, false) => StoreLookup::Refused,
            };
        }
        let first = shapes.proto(shape);
        let cell = match first.map(|first| prototypes.cell(first)) {
            Some(None) => return StoreLookup::Uncacheable,
            Some(cell) => cell,
            None => None,
        };
        match Self::find(&shapes, &prototypes, first, key) {
            Some((holder, property)) if is_accessor(property) => {
                return StoreLookup::Setter { holder: Some(holder), slot: property.slot, cell };
            }
            Some((_, property)) if !is_writable(property) => return StoreLookup::Refused,
            _ => {}
        }
        if !shapes.is_extensible(shape) {
            return StoreLookup::Refused;
        }
        match shapes.add(shape, key, Attributes::DATA) {
            Some(added) => StoreLookup::Add { to: added.to, slot: added.slot, cell, grows: added.grows },
            None => StoreLookup::Uncacheable,
        }
    }

    /// Adds the property a `StoreLookup::Add` for this object's shape described. Allocates only when the
    /// overflow array must grow; if that fails the object is unchanged.
    pub fn store_transition(
        &self,
        scope: &Scope<Value>,
        object: Local,
        to: ShapeId,
        slot: SlotIndex,
        value: Local,
    ) -> Result<(), OutOfMemory> {
        if let Some(index) = slot.as_overflow() {
            let capacity = self.shapes.borrow().overflow_capacity(to);
            self.reserve(scope, object, index, capacity)?;
        }
        self.store(scope, object, slot, value);
        self.set_shape(scope, object, to);
        Ok(())
    }

    /// The whole lookup with no cache: the object's own property or the nearest prototype's.
    pub fn get<'s>(&self, scope: &'s Scope<Value>, object: Local, key: PropertyKey) -> Found<'s> {
        if let Some(index) = key.as_index() {
            return self.get_element(scope, object, index);
        }
        let shape = self.shape(scope, object);
        let (holder, property) = {
            let (shapes, prototypes) = (self.shapes.borrow(), self.prototypes.borrow());
            match shapes.lookup(shape, key) {
                Some(property) => (None, property),
                None => match Self::find(&shapes, &prototypes, shapes.proto(shape), key) {
                    Some((holder, property)) => (Some(holder), property),
                    None => return Found::Absent,
                },
            }
        };
        let value = match holder {
            None => self.load(scope, object, property.slot),
            Some(holder) => self.load_from(scope, holder, property.slot),
        };
        match property.attributes.contains(Attributes::ACCESSOR) {
            true => Found::Accessor(value),
            false => Found::Data(value),
        }
    }

    /// An element of the object or of the nearest prototype that has one at this index.
    fn get_element<'s>(&self, scope: &'s Scope<Value>, object: Local, index: u32) -> Found<'s> {
        let to = scope.immediate(Value::undefined());
        let inner = scope.child();
        let at = inner.immediate(Value::undefined());
        inner.assign(at, object);
        loop {
            let look = inner.child();
            match self.get_index(&look, at, index) {
                Found::Data(value) => break (scope.assign(to, value), Found::Data(to)).1,
                Found::Accessor(pair) => break (scope.assign(to, pair), Found::Accessor(to)).1,
                Found::Absent => match self.prototype_of(&look, at) {
                    Some(proto) => inner.assign(at, proto),
                    None => break Found::Absent,
                },
            }
        }
    }

    /// A full collection that also frees the prototypes no object uses any more, and the shapes no object has.
    /// Returns the dead shape ids for caches to forget. The heap's own collections free neither.
    pub fn collect(&self, scope: &Scope<Value>) -> Vec<ShapeId> {
        {
            // An object keeps its prototype alive, and only its shape says which that is.
            let (shapes, prototypes) = (self.shapes.borrow(), self.prototypes.borrow());
            scope.heap().collect_with(|kind, meta| {
                let shape = ShapeId::from_bits(meta as u32).filter(|_| kind == KIND_OBJECT)?;
                Some(&prototypes.get(shapes.proto(shape)?).object)
            });
        }
        {
            let inner = scope.child();
            let is_dead = |record: &Record| !inner.get(inner.local(&record.object)).is_heap_pointer();
            self.prototypes.borrow_mut().sweep(is_dead);
        }
        self.sweep_shapes(scope.heap())
    }

    /// How long the object's overflow array is.
    pub fn overflow_len(&self, scope: &Scope<Value>, object: Local) -> u32 {
        let inner = scope.child();
        let array = inner.load(object, OVERFLOW);
        if inner.get(array).is_heap_pointer() {
            inner.slots(array)
        } else {
            0
        }
    }

    /// Frees the shapes no object in the heap has, and returns their ids for caches to forget. An object that is
    /// dead but not yet collected still counts, so call this after `Heap::collect`.
    pub fn sweep_shapes(&self, heap: &Heap<Value>) -> Vec<ShapeId> {
        let mut live = HashSet::new();
        heap.for_each_meta(|kind, meta| {
            if kind == KIND_OBJECT {
                live.extend(ShapeId::from_bits(meta as u32));
            }
        });
        // A primitive's shape is kept though no object has it.
        live.extend(self.realm.borrow().pinned.iter().map(|(shape, _)| *shape));
        self.shapes.borrow_mut().sweep(|shape| live.contains(&shape))
    }
}
