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

/// The one NaN a double may be: positive quiet NaN. Every other NaN is rewritten to this before boxing.
const CANON_NAN: u64 = 0x7FF8_0000_0000_0000;
/// Tag values (high 16 bits). All are negative NaN patterns, which `from_f64` never produces, and they skip
/// 0xFFF8, the default NaN some hardware generates.
const T_INT32: u64 = 0xFFF1;
const T_UNDEFINED: u64 = 0xFFF2;
const T_NULL: u64 = 0xFFF3;
const T_BOOL: u64 = 0xFFF4;
const T_HOLE: u64 = 0xFFF5;
const T_STRING: u64 = 0xFFFA;
const T_SYMBOL: u64 = 0xFFFB;
const T_BIGINT: u64 = 0xFFFC;
const T_OBJECT: u64 = 0xFFFD;
const PAYLOAD_MASK: u64 = (1 << 48) - 1;

/// A 64-bit NaN-boxed value. `==` compares the bits, so it is neither `===` nor `Object.is`: `int32(1)` and
/// `from_f64(1.0)` differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Value(u64);

impl Value {
    const fn tagged(tag: u64, payload: u64) -> Value {
        Value((tag << 48) | payload)
    }

    fn pointer(tag: u64, addr: u64) -> Value {
        assert!(addr <= PAYLOAD_MASK, "address {addr:#x} does not fit in 48 bits");
        Value::tagged(tag, addr)
    }

    /// A double as itself; any NaN becomes the canonical NaN.
    pub fn from_f64(d: f64) -> Value {
        if d.is_nan() {
            Value(CANON_NAN)
        } else {
            Value(d.to_bits())
        }
    }

    pub fn int32(i: i32) -> Value {
        Value::tagged(T_INT32, u64::from(i as u32))
    }

    /// `int32` when it fits, otherwise the nearest double (the equal one up to 2^53).
    pub fn from_i64(i: i64) -> Value {
        match i32::try_from(i) {
            Ok(small) => Value::int32(small),
            Err(_) => Value::from_f64(i as f64),
        }
    }

    /// `int32` for an exact in-range integer that is not `-0`, otherwise a double.
    pub fn number(d: f64) -> Value {
        let i = d as i32;
        if f64::from(i) == d && !(i == 0 && d.is_sign_negative()) {
            Value::int32(i)
        } else {
            Value::from_f64(d)
        }
    }

    pub const fn undefined() -> Value {
        Value::tagged(T_UNDEFINED, 0)
    }

    pub const fn null() -> Value {
        Value::tagged(T_NULL, 0)
    }

    pub const fn bool(b: bool) -> Value {
        Value::tagged(T_BOOL, b as u64)
    }

    /// Internal marker (missing array element, uninitialised binding); never a user value.
    pub const fn hole() -> Value {
        Value::tagged(T_HOLE, 0)
    }

    /// The pointer constructors take the heap address as an integer; this crate never dereferences it.
    pub fn string(addr: u64) -> Value {
        Value::pointer(T_STRING, addr)
    }

    pub fn symbol(addr: u64) -> Value {
        Value::pointer(T_SYMBOL, addr)
    }

    pub fn bigint(addr: u64) -> Value {
        Value::pointer(T_BIGINT, addr)
    }

    pub fn object(addr: u64) -> Value {
        Value::pointer(T_OBJECT, addr)
    }

    pub const fn bits(self) -> u64 {
        self.0
    }

    /// The value whose `bits` these are. Other bits still give a harmless value here, but a stray pointer tag must
    /// never reach the heap, so only `sg-heap` should need this.
    pub const fn from_bits(bits: u64) -> Value {
        Value(bits)
    }

    pub fn kind(self) -> Kind {
        match self.0 >> 48 {
            T_INT32 => Kind::Int32,
            T_UNDEFINED => Kind::Undefined,
            T_NULL => Kind::Null,
            T_BOOL => Kind::Bool,
            T_HOLE => Kind::Hole,
            T_STRING => Kind::String,
            T_SYMBOL => Kind::Symbol,
            T_BIGINT => Kind::BigInt,
            T_OBJECT => Kind::Object,
            _ => Kind::Double,
        }
    }

    pub fn as_f64(self) -> Option<f64> {
        (self.kind() == Kind::Double).then(|| f64::from_bits(self.0))
    }

    pub fn as_int32(self) -> Option<i32> {
        (self.kind() == Kind::Int32).then_some(self.0 as u32 as i32)
    }

    pub fn as_bool(self) -> Option<bool> {
        (self.kind() == Kind::Bool).then_some(self.0 & 1 == 1)
    }

    /// The 48-bit payload of a tagged value (the address for a heap pointer).
    pub const fn payload(self) -> u64 {
        self.0 & PAYLOAD_MASK
    }

    pub fn is_heap_pointer(self) -> bool {
        matches!(self.kind(), Kind::String | Kind::Symbol | Kind::BigInt | Kind::Object)
    }
}
