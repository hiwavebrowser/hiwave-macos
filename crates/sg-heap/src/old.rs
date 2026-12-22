//! The old space: 256 KB pages of objects and free chunks, and one mapping for each large object.
//!
//! A page is always a row of objects and free chunks with no gap, so a sweep can walk it. A free chunk is one
//! word, `FREE` with its length in the slot-count bits, and then unused words.

use crate::space::{self, Space};
use crate::{header_slots, OutOfMemory, HEADER_WORDS, LARGE_BYTES, MARKED, PAGE_BYTES, POISON};

/// Header bit of a free chunk.
const FREE: u64 = 1 << 4;
const PAGE_WORDS: usize = PAGE_BYTES / 8;
/// How many chunks of the request's own size class are tried before a larger class is.
const TRIES: usize = 8;

const fn free_header(words: usize) -> u64 {
    (words as u64) << 32 | FREE
}

/// The size class of a free chunk: the power of two at or below its length.
const fn class(words: usize) -> usize {
    words.ilog2() as usize
}

#[derive(Default)]
pub(crate) struct OldSpace {
    pages: Vec<Space>,
    large: Vec<Space>,
    /// Free chunks as (address, words), by size class.
    free: [Vec<(u64, usize)>; class(PAGE_WORDS) + 1],
    /// Bytes of objects, dead ones included until they are swept.
    used: usize,
    mapped: usize,
}

impl OldSpace {
    pub(crate) fn used_bytes(&self) -> usize {
        self.used
    }

    pub(crate) fn mapped_bytes(&self) -> usize {
        self.mapped
    }

    /// Room for an object of `words` words. The caller writes its header before anything walks the page.
    pub(crate) fn alloc(&mut self, words: usize) -> Result<u64, OutOfMemory> {
        let addr = if words * 8 > LARGE_BYTES {
            let space = Space::new(words)?;
            let addr = space.start();
            self.mapped += words * 8;
            self.large.push(space);
            addr
        } else {
            let (addr, found) = match self.take(words) {
                Some(chunk) => chunk,
                None => self.map_page()?,
            };
            self.give(addr + words as u64 * 8, found - words);
            addr
        };
        self.used += words * 8;
        Ok(addr)
    }

    /// Removes a free chunk of at least `words` words from its list.
    fn take(&mut self, words: usize) -> Option<(u64, usize)> {
        // Objects of one size leave holes of that size, in the class where not every chunk fits.
        let own = &mut self.free[class(words)];
        if let Some(back) = own.iter().rev().take(TRIES).position(|chunk| chunk.1 >= words) {
            return Some(own.swap_remove(own.len() - 1 - back));
        }
        self.free[class(words) + 1..].iter_mut().find_map(Vec::pop)
    }

    /// Makes `words` words at `addr` a free chunk. One word alone stays unusable until its neighbours are free.
    fn give(&mut self, addr: u64, words: usize) {
        if words == 0 {
            return;
        }
        // SAFETY: the caller gives up `words` words of a page of this space.
        unsafe { space::write(addr, free_header(words)) };
        if words >= HEADER_WORDS {
            self.free[class(words)].push((addr, words));
        }
    }

    fn map_page(&mut self) -> Result<(u64, usize), OutOfMemory> {
        let page = Space::new(PAGE_WORDS)?;
        let addr = page.start();
        self.pages.push(page);
        self.mapped += PAGE_BYTES;
        Ok((addr, PAGE_WORDS))
    }

    /// Calls `f` with the address of every object, dead ones included until a sweep.
    pub(crate) fn for_each_object(&self, mut f: impl FnMut(u64)) {
        self.large.iter().for_each(|space| f(space.start()));
        for page in &self.pages {
            let end = page.start() + PAGE_BYTES as u64;
            let mut at = page.start();
            while at < end {
                // SAFETY: `at` is the first word of an object or a free chunk, and they fill the page.
                let header = unsafe { space::read(at) };
                if header & FREE == 0 {
                    f(at);
                    at += HEADER_WORDS as u64 * 8;
                }
                at += header_slots(header) as u64 * 8;
            }
        }
    }

    /// Frees every object without a mark and clears the marks. Pages and mappings with nothing left are returned
    /// to the system. `poison` overwrites the freed memory. Returns the bytes of the freed objects.
    pub(crate) fn sweep(&mut self, poison: bool) -> usize {
        let before = self.used;
        self.free.iter_mut().for_each(Vec::clear);
        let mut large = std::mem::take(&mut self.large);
        large.retain(|space| {
            let live = clear_mark(space.start());
            if !live {
                let bytes = space.words() * 8;
                self.used -= bytes;
                self.mapped -= bytes;
            }
            live
        });
        self.large = large;
        let mut pages = std::mem::take(&mut self.pages);
        pages.retain(|page| self.sweep_page(page, poison));
        self.pages = pages;
        before - self.used
    }

    /// Returns false when the page is empty.
    fn sweep_page(&mut self, page: &Space, poison: bool) -> bool {
        let end = page.start() + PAGE_BYTES as u64;
        let mut at = page.start();
        // The start of the free run that ends at `at`.
        let mut run = at;
        while at < end {
            // SAFETY: `at` is the first word of an object or a free chunk, and they fill the page.
            let header = unsafe { space::read(at) };
            if header & FREE != 0 {
                at += header_slots(header) as u64 * 8;
                continue;
            }
            let bytes = (HEADER_WORDS + header_slots(header)) * 8;
            if clear_mark(at) {
                self.free_run(run, at, poison);
                run = at + bytes as u64;
            } else {
                self.used -= bytes;
            }
            at += bytes as u64;
        }
        if run == page.start() {
            self.mapped -= PAGE_BYTES;
            return false;
        }
        self.free_run(run, end, poison);
        true
    }

    fn free_run(&mut self, start: u64, end: u64, poison: bool) {
        if poison {
            for addr in (start..end).step_by(8) {
                // SAFETY: the run is inside a page, and nothing live is in it.
                unsafe { space::write(addr, POISON) };
            }
        }
        self.give(start, (end - start) as usize / 8);
    }
}

/// Clears the mark of the object at `addr`; whether it had one.
fn clear_mark(addr: u64) -> bool {
    // SAFETY: the callers pass the address of an object's header.
    unsafe {
        let header = space::read(addr);
        space::write(addr, header & !MARKED);
        header & MARKED != 0
    }
}
