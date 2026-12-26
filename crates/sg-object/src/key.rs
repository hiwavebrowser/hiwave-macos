/// What names a property. Compared by its bits, and not a heap pointer, so a collection never changes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PropertyKey(u64);

const INDEX: u64 = 1 << 32;
const SYMBOL: u64 = 2 << 32;
const PRIVATE: u64 = 4 << 32;

impl PropertyKey {
    /// An interned string that is not an array index, by its number in the atom table.
    pub const fn string(atom: u32) -> Self {
        PropertyKey(atom as u64)
    }

    /// A symbol, by its number in the atom table.
    pub const fn symbol(atom: u32) -> Self {
        PropertyKey(SYMBOL | atom as u64)
    }

    /// A private name (`#x`), by the number its class was given for it.
    pub const fn private(number: u32) -> Self {
        PropertyKey(PRIVATE | number as u64)
    }

    /// An array index; `None` for 2^32 - 1, which is an ordinary string key.
    pub const fn index(index: u32) -> Option<Self> {
        if index == u32::MAX {
            None
        } else {
            Some(PropertyKey(INDEX | index as u64))
        }
    }

    /// The index, atom number or private name's number the key was made from.
    pub const fn number(self) -> u32 {
        self.0 as u32
    }

    pub const fn is_symbol(self) -> bool {
        self.0 & SYMBOL != 0
    }

    pub const fn is_private(self) -> bool {
        self.0 & PRIVATE != 0
    }

    pub const fn as_index(self) -> Option<u32> {
        if self.0 & INDEX != 0 {
            Some(self.0 as u32)
        } else {
            None
        }
    }
}
