//! sg-value: the value representation (SG1, see docs/design/SG1-VALUES-HEAP.md section 3).
//!
//! A `Value` is 64 bits. A double is stored as itself; every NaN is canonicalized first, so the negative NaN
//! range is free for tags. Immediates need no rooting; a heap pointer value must not be kept across an
//! allocation (the handle model in `sg-heap` enforces that).
#![forbid(unsafe_code)]

/// What a `Value` holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Double,
    Int32,
    Undefined,
    Null,
    Bool,
    Hole,
    String,
    Symbol,
    BigInt,
    Object,
}

/// A 64-bit NaN-boxed value. Equality is bit equality.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Value(u64);

impl Value {
    pub fn from_f64(_d: f64) -> Value {
        todo!()
    }
    pub fn int32(_i: i32) -> Value {
        todo!()
    }
    pub fn from_i64(_i: i64) -> Value {
        todo!()
    }
    pub fn number(_d: f64) -> Value {
        todo!()
    }
    pub fn undefined() -> Value {
        todo!()
    }
    pub fn null() -> Value {
        todo!()
    }
    pub fn bool(_b: bool) -> Value {
        todo!()
    }
    pub fn hole() -> Value {
        todo!()
    }
    pub fn string(_addr: u64) -> Value {
        todo!()
    }
    pub fn symbol(_addr: u64) -> Value {
        todo!()
    }
    pub fn bigint(_addr: u64) -> Value {
        todo!()
    }
    pub fn object(_addr: u64) -> Value {
        todo!()
    }
    pub fn bits(self) -> u64 {
        self.0
    }
    pub fn kind(self) -> Kind {
        todo!()
    }
    pub fn as_f64(self) -> Option<f64> {
        todo!()
    }
    pub fn as_int32(self) -> Option<i32> {
        todo!()
    }
    pub fn as_bool(self) -> Option<bool> {
        todo!()
    }
    pub fn payload(self) -> u64 {
        todo!()
    }
    pub fn is_heap_pointer(self) -> bool {
        todo!()
    }
}
