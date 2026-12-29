//! A block of 8-byte words with a bump pointer, and raw access to words by address.

use crate::OutOfMemory;
use std::alloc::{alloc_zeroed, dealloc, Layout};

/// A fixed block of memory. Addresses in it stay valid until it is dropped, even if the `Space` itself moves.
pub(crate) struct Space {
    block: *mut u8,
    layout: Layout,
    start: u64,
    top: u64,
    end: u64,
    /// One bit per word, set where an object starts.
    starts: Vec<u64>,
}

impl Space {
    pub(crate) fn new(words: usize) -> Result<Self, OutOfMemory> {
        assert!(words > 0);
        let layout = Layout::array::<u64>(words).map_err(|_| OutOfMemory)?;
        // SAFETY: the layout is not empty.
        let block = unsafe { alloc_zeroed(layout) };
        if block.is_null() {
            return Err(OutOfMemory);
        }
        let start = block.expose_provenance() as u64;
        let end = start + layout.size() as u64;
        let space = Space { block, layout, start, top: start, end, starts: vec![0; words.div_ceil(64)] };
        // A value has 48 bits for an address.
        if end > 1 << 48 {
            return Err(OutOfMemory);
        }
        Ok(space)
    }

    /// The next `words` words, or `None` if they do not fit.
    pub(crate) fn bump(&mut self, words: usize) -> Option<u64> {
        let bytes = words as u64 * 8;
        if bytes > self.end - self.top {
            return None;
        }
        let addr = self.top;
        self.top += bytes;
        self.set_start(addr);
        Some(addr)
    }

    /// The word and bit of `starts` for an address in this block.
    fn bit(&self, addr: u64) -> (usize, u64) {
        let word = ((addr - self.start) / 8) as usize;
        (word / 64, 1 << (word % 64))
    }

    /// Records that an object starts at `addr`, a word of this block.
    pub(crate) fn set_start(&mut self, addr: u64) {
        let (at, bit) = self.bit(addr);
        self.starts[at] |= bit;
    }

    pub(crate) fn clear_start(&mut self, addr: u64) {
        let (at, bit) = self.bit(addr);
        self.starts[at] &= !bit;
    }

    /// Whether an object starts at `addr`, which may be any number.
    pub(crate) fn is_start(&self, addr: u64) -> bool {
        if !self.contains(addr) || !addr.is_multiple_of(8) {
            return false;
        }
        let (at, bit) = self.bit(addr);
        self.starts[at] & bit != 0
    }

    pub(crate) fn contains(&self, addr: u64) -> bool {
        (self.start..self.end).contains(&addr)
    }

    pub(crate) fn words(&self) -> usize {
        ((self.end - self.start) / 8) as usize
    }

    pub(crate) fn used_bytes(&self) -> usize {
        (self.top - self.start) as usize
    }

    pub(crate) fn start(&self) -> u64 {
        self.start
    }

    pub(crate) fn end(&self) -> u64 {
        self.end
    }

    pub(crate) fn top(&self) -> u64 {
        self.top
    }

    pub(crate) fn reset(&mut self) {
        self.top = self.start;
        self.starts.fill(0);
    }

    pub(crate) fn fill(&mut self, word: u64) {
        for addr in (self.start..self.end).step_by(8) {
            // SAFETY: `addr` is an aligned word of this block.
            unsafe { write(addr, word) };
        }
    }
}

impl Drop for Space {
    fn drop(&mut self) {
        // SAFETY: `block` was allocated with `layout` in `new` and is freed only here.
        unsafe { dealloc(self.block, self.layout) };
    }
}

/// # Safety
/// `addr` is an aligned word of a `Space` that is still alive.
pub(crate) unsafe fn read(addr: u64) -> u64 {
    // SAFETY: the caller's contract; `Space::new` exposed the block's provenance.
    unsafe { std::ptr::with_exposed_provenance::<u64>(addr as usize).read() }
}

/// # Safety
/// `addr` is an aligned word of a `Space` that is still alive.
pub(crate) unsafe fn write(addr: u64, word: u64) {
    // SAFETY: the caller's contract; no reference to a block's memory ever exists, only its raw pointer.
    unsafe { std::ptr::with_exposed_provenance_mut::<u64>(addr as usize).write(word) }
}
