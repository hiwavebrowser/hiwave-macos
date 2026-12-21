//! A block of 8-byte words with a bump pointer, and raw access to words by address.

use std::cell::UnsafeCell;

/// A fixed block of memory. Addresses in it stay valid until it is dropped, even if the `Space` itself moves.
pub(crate) struct Space {
    block: *mut [UnsafeCell<u64>],
    start: u64,
    top: u64,
    end: u64,
}

impl Space {
    pub(crate) fn new(words: usize) -> Self {
        let block: Box<[UnsafeCell<u64>]> = (0..words).map(|_| UnsafeCell::new(0)).collect();
        let block = Box::into_raw(block);
        let start = block.cast::<u64>().expose_provenance() as u64;
        let end = start + words as u64 * 8;
        assert!(end <= 1 << 48, "address {end:#x} does not fit in a value");
        Space { block, start, top: start, end }
    }

    /// The next `words` words, or `None` if they do not fit.
    pub(crate) fn bump(&mut self, words: usize) -> Option<u64> {
        let bytes = words as u64 * 8;
        if bytes > self.end - self.top {
            return None;
        }
        let addr = self.top;
        self.top += bytes;
        Some(addr)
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

    pub(crate) fn top(&self) -> u64 {
        self.top
    }

    pub(crate) fn reset(&mut self) {
        self.top = self.start;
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
        // SAFETY: `block` came from `Box::into_raw` in `new` and is freed only here.
        drop(unsafe { Box::from_raw(self.block) });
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
    // SAFETY: the caller's contract; the block is `UnsafeCell`, so writing through a shared space is allowed.
    unsafe { std::ptr::with_exposed_provenance_mut::<u64>(addr as usize).write(word) }
}
