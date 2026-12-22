//! Short names for the values the heap's tests use.

use sg_value::Value;

pub type W = Value;

/// What a new slot holds.
pub const NONE: W = Value::undefined();

pub fn int(i: u32) -> W {
    Value::int32(i as i32)
}

pub fn as_int(value: W) -> u32 {
    value.as_int32().unwrap_or_else(|| panic!("{value:?} is not an integer")) as u32
}
