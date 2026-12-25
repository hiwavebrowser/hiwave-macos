//! The interpreter's word over `sg_value::Value`: neither is this crate's, so it wraps one.

use sg_vm::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Value(pub(crate) sg_value::Value);

impl sg_vm::Word for Value {
    fn from_f64(d: f64) -> Self {
        Value(sg_value::Value::from_f64(d))
    }

    #[inline(always)]
    fn int32(i: i32) -> Self {
        Value(sg_value::Value::int32(i))
    }

    fn undefined() -> Self {
        Value(sg_value::Value::undefined())
    }

    fn null() -> Self {
        Value(sg_value::Value::null())
    }

    fn bool(b: bool) -> Self {
        Value(sg_value::Value::bool(b))
    }

    fn hole() -> Self {
        Value(sg_value::Value::hole())
    }

    fn bits(self) -> u64 {
        self.0.bits()
    }

    #[inline(always)]
    fn kind(self) -> Kind {
        match self.0.kind() {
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
        self.0.as_int32()
    }

    #[inline(always)]
    fn as_f64(self) -> Option<f64> {
        self.0.as_f64()
    }

    fn as_bool(self) -> Option<bool> {
        self.0.as_bool()
    }
}
