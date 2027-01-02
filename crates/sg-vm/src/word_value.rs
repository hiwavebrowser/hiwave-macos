//! The object model's value as the interpreter's word, so that a store hands the heap's own slots to the interpreter as
//! they are. The only use this crate makes of `sg_value`; the stand-in in `model` has a word of its own.

use crate::store::{Kind, Word};
use sg_value::Value;

impl Word for Value {
    fn from_f64(d: f64) -> Self {
        Value::from_f64(d)
    }

    #[inline(always)]
    fn int32(i: i32) -> Self {
        Value::int32(i)
    }

    fn undefined() -> Self {
        Value::undefined()
    }

    fn null() -> Self {
        Value::null()
    }

    fn bool(b: bool) -> Self {
        Value::bool(b)
    }

    fn hole() -> Self {
        Value::hole()
    }

    fn bits(self) -> u64 {
        Value::bits(self)
    }

    #[inline(always)]
    fn from_value_bits(bits: u64) -> Option<Self> {
        Some(Value::from_bits(bits))
    }

    #[inline(always)]
    fn kind(self) -> Kind {
        match Value::kind(self) {
            sg_value::Kind::Double => Kind::Double,
            sg_value::Kind::Int32 => Kind::Int32,
            sg_value::Kind::Undefined => Kind::Undefined,
            sg_value::Kind::Null => Kind::Null,
            sg_value::Kind::Bool => Kind::Bool,
            sg_value::Kind::Hole => Kind::Hole,
            sg_value::Kind::String => Kind::String,
            sg_value::Kind::Symbol => Kind::Symbol,
            sg_value::Kind::BigInt => Kind::BigInt,
            sg_value::Kind::Object => Kind::Object,
        }
    }

    #[inline(always)]
    fn as_int32(self) -> Option<i32> {
        Value::as_int32(self)
    }

    #[inline(always)]
    fn as_f64(self) -> Option<f64> {
        Value::as_f64(self)
    }

    fn as_bool(self) -> Option<bool> {
        Value::as_bool(self)
    }
}
