//! sg-object: shapes, elements kinds and property storage (SG2).
//!
//! So far: property keys, the shape table, and objects on the heap with their own properties. A shape says which
//! own properties an object has, where each value is stored, its prototype, its class and whether it can grow.
//! Objects built the same way share one, so a cache that remembers a shape can skip the lookup. Array indices are
//! elements and never appear in a shape. An object that loses a key out of order, or has more than 1,024, gets a
//! dictionary: a shape of its own that changes in place. A prototype has a record and a validity cell, and
//! `Objects::lookup_get` and `lookup_set` say where a property is and what a cache may keep of the answer.
//! Elements are stored by index beside the shape, with a kind in the object's header that says what they hold.
//! `define_property`, `set` and `delete` are what script's own operations do, with the attributes checked.
//! A realm has one global object with a cell per name, and a pinned shape for each kind of primitive.
//! An array's `length` is an own property that follows its elements and cuts them.
//! Not yet: freezing, an assignment with another receiver.
#![forbid(unsafe_code)]

mod array;
mod elements;
mod integrity;
mod key;
mod lookup;
mod object;
mod property;
mod prototypes;
mod realm;
mod shape;

pub use array::CLASS_ARRAY;
pub use elements::{ElementsKind, MAX_GAP};
pub use integrity::Integrity;
pub use key::PropertyKey;
pub use lookup::{Found, Lookup, StoreLookup, ValidityCell};
pub use object::{DefineError, Deleted, Objects, KIND_OBJECT, KIND_STORE};
pub use property::{Descriptor, OwnProperty, Stored, KIND_PAIR};
pub use realm::{GlobalCell, GlobalState, KIND_FIRST_FREE};
pub use shape::{
    Added, Attributes, Property, ProtoId, Root, ShapeId, ShapeTable, SlotIndex, MAX_CHANGES, MAX_PROPERTIES,
};
