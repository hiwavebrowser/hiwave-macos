//! sg-object: shapes, elements kinds and property storage (SG2).
//!
//! Property keys, the shape table and objects on the heap (`object`). A shape says which own properties an object has, where each value
//! is stored, its prototype, its class and whether it can grow. Objects built the same way share one, so a
//! cache that remembers a shape can skip the lookup. Array indices are elements: only a dictionary, one
//! object's own shape, holds any.
#![forbid(unsafe_code)]

mod hash;
mod key;
pub mod object;
mod shape;
pub mod table;

pub use hash::Seed;
pub use key::PropertyKey;
pub use object::{Elements, Own};
pub use shape::{Added, Attributes, Property, ProtoId, Root, ShapeId, ShapeTable, SlotIndex, MAX_PROPERTIES};
