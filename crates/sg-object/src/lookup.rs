//! What a property lookup found, and what a cache may remember about it.

use crate::{ProtoId, ShapeId, SlotIndex};

/// Proof that nothing changed on a prototype chain since it was given out. It covers one prototype object and
/// every prototype above it, and dies for good when a key is added to, removed from or reconfigured on any of
/// them, or one of them gets another prototype. Writing a data property's value does not kill it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ValidityCell {
    pub(crate) record: ProtoId,
    pub(crate) epoch: u32,
}

/// The answer to "where is this property read from". Each answer but the last holds for every object with the
/// receiver's shape, for as long as its cell (if it has one) is valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lookup {
    /// A data property in the object itself.
    Own { slot: SlotIndex },
    /// A data property of `holder`, a prototype. When the receiver is itself a prototype, this is also the answer
    /// for its own properties, with the receiver as `holder`: its shape is a dictionary and proves nothing alone.
    Proto { holder: ProtoId, slot: SlotIndex, cell: ValidityCell },
    /// An accessor: the slot holds the pair of functions. `holder` and `cell` are `None` for the object's own.
    Getter { holder: Option<ProtoId>, slot: SlotIndex, cell: Option<ValidityCell> },
    /// Nowhere on the chain. No cell when the object has no prototype.
    Absent { cell: Option<ValidityCell> },
    /// True for this object now, and nothing a cache may keep: use `Objects::get`.
    Uncacheable,
}

/// The answer to "what does a store to this property do".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreLookup {
    /// A writable data property in the object itself.
    Own { slot: SlotIndex },
    /// The key is new: `Objects::store_transition` adds it. `cell` covers setters and read-only properties that
    /// may appear on the chain; `None` when the object has no prototype.
    Add { to: ShapeId, slot: SlotIndex, cell: Option<ValidityCell>, grows: bool },
    /// An accessor: the slot holds the pair of functions. `holder` and `cell` are `None` for the object's own.
    Setter { holder: Option<ProtoId>, slot: SlotIndex, cell: Option<ValidityCell> },
    /// The store does nothing: a read-only property, own or inherited, or a new key on an object that takes
    /// none. Strict code throws. Not for a cache.
    Refused,
    /// Nothing a cache may keep: an index, a dictionary, an array's length. Use `Objects::set`.
    Uncacheable,
}

/// What `Objects::get` found.
#[derive(Clone, Copy)]
pub enum Found<'s> {
    Data(sg_heap::Local<'s>),
    /// The pair of functions; the caller calls the getter.
    Accessor(sg_heap::Local<'s>),
    Absent,
}
