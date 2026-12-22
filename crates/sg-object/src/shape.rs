use crate::PropertyKey;
use std::num::NonZeroU32;

/// The most keys a shape can have; an object with more is a dictionary.
pub const MAX_PROPERTIES: u32 = 1024;

/// One shape of one `ShapeTable`. An id is used again only after `ShapeTable::sweep` has reported it dead.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShapeId(NonZeroU32);

impl ShapeId {
    /// For the object's header.
    pub const fn to_bits(self) -> u32 {
        self.0.get()
    }
}

/// A prototype object, by its number in the table of prototypes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProtoId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Attributes(u8);

impl Attributes {
    pub const WRITABLE: Attributes = Attributes(1);
    pub const ENUMERABLE: Attributes = Attributes(2);
    pub const CONFIGURABLE: Attributes = Attributes(4);
    /// The slot holds a getter and setter pair, not the value.
    pub const ACCESSOR: Attributes = Attributes(8);
    /// What an assignment or an object literal makes.
    pub const DATA: Attributes = Attributes(7);

    pub const fn contains(self, other: Attributes) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn with(self, other: Attributes) -> Attributes {
        Attributes(self.0 | other.0)
    }

    pub const fn without(self, other: Attributes) -> Attributes {
        Attributes(self.0 & !other.0)
    }
}

/// Where a value is: in the object, or in the array its later properties go to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SlotIndex(u32);

impl SlotIndex {
    const OVERFLOW: u32 = 1 << 31;

    pub const fn inline(slot: u8) -> Self {
        SlotIndex(slot as u32)
    }

    pub const fn overflow(slot: u32) -> Self {
        SlotIndex(Self::OVERFLOW | slot)
    }

    pub const fn as_inline(self) -> Option<u8> {
        if self.0 & Self::OVERFLOW == 0 {
            Some(self.0 as u8)
        } else {
            None
        }
    }

    pub const fn as_overflow(self) -> Option<u32> {
        if self.0 & Self::OVERFLOW != 0 {
            Some(self.0 & !Self::OVERFLOW)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Property {
    pub slot: SlotIndex,
    pub attributes: Attributes,
}

/// What `ShapeTable::add` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Added {
    pub to: ShapeId,
    pub slot: SlotIndex,
    /// The overflow array must grow to `ShapeTable::overflow_capacity(to)` before the value is stored.
    pub grows: bool,
}

/// What an object has before its first property.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Root {
    pub proto: Option<ProtoId>,
    /// What sort of object it is (ordinary, array, function, ...); the meaning is the caller's.
    pub class: u8,
    /// How many properties are stored in the object itself.
    pub inline_slots: u8,
}

/// Every shape of one realm's heap.
#[derive(Default)]
pub struct ShapeTable {}

#[allow(unused_variables)]
impl ShapeTable {
    pub fn new() -> Self {
        todo!()
    }

    pub fn len(&self) -> usize {
        todo!()
    }

    /// The shape of a new object with no properties.
    pub fn root(&mut self, root: Root) -> ShapeId {
        todo!()
    }

    pub fn proto(&self, id: ShapeId) -> Option<ProtoId> {
        todo!()
    }

    pub fn class(&self, id: ShapeId) -> u8 {
        todo!()
    }

    pub fn is_extensible(&self, id: ShapeId) -> bool {
        todo!()
    }

    pub fn property_count(&self, id: ShapeId) -> u32 {
        todo!()
    }

    /// How long the overflow array of an object with this shape is: 0, 4, 8, 16, ...
    pub fn overflow_capacity(&self, id: ShapeId) -> u32 {
        todo!()
    }

    pub fn lookup(&self, id: ShapeId, key: PropertyKey) -> Option<Property> {
        todo!()
    }

    /// The properties in the order they were added.
    pub fn properties(&self, id: ShapeId) -> impl Iterator<Item = (PropertyKey, Property)> + '_ {
        std::iter::from_fn(|| todo!())
    }

    /// The shape after adding `key`. `None` when there are too many for a shape. Panics if the shape has the key or
    /// is not extensible, or if the key is an array index.
    pub fn add(&mut self, id: ShapeId, key: PropertyKey, attributes: Attributes) -> Option<Added> {
        todo!()
    }

    /// The shape after changing the attributes of `key`, which keeps its slot. Panics if the shape lacks it.
    pub fn reconfigure(&mut self, id: ShapeId, key: PropertyKey, attributes: Attributes) -> ShapeId {
        todo!()
    }

    pub fn set_proto(&mut self, id: ShapeId, proto: Option<ProtoId>) -> ShapeId {
        todo!()
    }

    pub fn prevent_extensions(&mut self, id: ShapeId) -> ShapeId {
        todo!()
    }

    /// The shape after deleting `key`, if adding it was the shape's last step; otherwise `None`, and the object must
    /// become a dictionary. Panics if the shape lacks the key.
    pub fn remove(&self, id: ShapeId, key: PropertyKey) -> Option<ShapeId> {
        todo!()
    }

    /// Frees every shape that `is_live` does not name and that no live shape was made from, and returns their ids.
    /// Whoever remembers one of these must forget it before the next shape is made: the ids will be used again.
    pub fn sweep(&mut self, is_live: impl Fn(ShapeId) -> bool) -> Vec<ShapeId> {
        todo!()
    }
}
