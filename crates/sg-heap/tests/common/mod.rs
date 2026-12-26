//! Short names for the values the heap's tests use.

use sg_value::Value;

pub type W = Value;

/// What a new slot holds.
#[allow(dead_code)] // Not every test target that shares this file uses it.
pub const NONE: W = Value::undefined();

pub fn int(i: u32) -> W {
    Value::int32(i as i32)
}
