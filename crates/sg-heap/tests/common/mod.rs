//! A word encoding for the heap's own tests: odd is a small integer, anything else is `kind << 48 | address`.

use sg_heap::Word;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct W(u64);

pub const NONE: W = W(1);

/// Bit 40 keeps the integer 0 apart from `NONE`.
pub fn int(i: u32) -> W {
    W(u64::from(i) << 1 | 1 | 1 << 40)
}

impl W {
    pub fn as_int(self) -> u32 {
        assert!(self.0 & 1 == 1 && self != NONE, "{self:?} is not an integer");
        (self.0 >> 1) as u32
    }
}

// SAFETY: addresses are multiples of 8 below 2^48, so the kind, the address and the odd immediates never overlap.
unsafe impl Word for W {
    const EMPTY: W = NONE;
    fn bits(self) -> u64 {
        self.0
    }
    fn from_bits(bits: u64) -> W {
        W(bits)
    }
    fn pointer(kind: u16, addr: u64) -> W {
        W(u64::from(kind) << 48 | addr)
    }
    fn addr(self) -> Option<u64> {
        (self.0 & 1 == 0).then_some(self.0 & ((1 << 48) - 1))
    }
}
