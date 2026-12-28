//! How a `Value` points into the heap. The impl is here and not in `sg-value`, which forbids unsafe code.

use crate::Word;
use sg_value::Value;

/// The top two bits of a header's kind say which pointer tag a value gets for the object; the other 14 are free
/// for the layout. The collector reads them to rebuild a pointer after a move.
/// `BIGINT` has both bits set, so it is also their mask.
pub const OBJECT: u16 = 0;
pub const STRING: u16 = 1 << 14;
pub const SYMBOL: u16 = 2 << 14;
pub const BIGINT: u16 = 3 << 14;

// SAFETY: a `Value` is its bits. Each pointer constructor stores an address below 2^48 as the payload under its
// own tag, `addr` returns the payload for exactly those tags, and `undefined` has another tag. The one panic is
// for an address of 2^48 or more, and `Space::new` refuses to map one.
unsafe impl Word for Value {
    const EMPTY: Value = Value::undefined();

    fn bits(self) -> u64 {
        Value::bits(self)
    }

    fn from_bits(bits: u64) -> Value {
        Value::from_bits(bits)
    }

    #[inline]
    fn pointer(kind: u16, addr: u64) -> Value {
        match kind & BIGINT {
            STRING => Value::string(addr),
            SYMBOL => Value::symbol(addr),
            BIGINT => Value::bigint(addr),
            _ => Value::object(addr),
        }
    }

    #[inline]
    fn addr(self) -> Option<u64> {
        self.is_heap_pointer().then_some(self.payload())
    }
}
