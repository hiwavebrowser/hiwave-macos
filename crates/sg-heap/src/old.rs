//! The old space: 256 KB pages of objects and free chunks, and one mapping for each large object.
//!
//! A page is always a row of objects and free chunks with no gap, so a sweep can walk it. A free chunk is one
//! word, `FREE` with its length in the slot-count bits, and then unused words.

use crate::bytes::Blocks;
use crate::cards::Cards;
use crate::host::HostPayloads;
use crate::space::{self, Space};
use crate::weak::WeakState;
use crate::{header_slots, OutOfMemory, HEADER_WORDS, LARGE_BYTES, MARKED, PAGE_BYTES, POISON};
use std::cell::Cell;
use std::collections::BTreeMap;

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

const STARTS_CACHE_LEN: usize = 16384;
const PAGE_CACHE_LEN: usize = 1024;
const PAGE_SHIFT: u32 = PAGE_BYTES.trailing_zeros();

pub(crate) struct OldSpace {
    /// 256 KB pages sorted by starting address for O(1) cached / O(log N) contiguous binary-search lookup.
    pages: Vec<Space>,
    /// Large object mappings, keyed by first address.
    large: BTreeMap<u64, Space>,
    /// Exact, positive object starts. Zero is never a mapped object. Old objects do
    /// not move, and only sweep can remove a start or release a mapping.
    starts: [Cell<u64>; STARTS_CACHE_LEN],
    /// Direct-mapped cache from `(addr >> PAGE_SHIFT)` to index in `pages` (`u32::MAX` = empty).
    page_cache: [Cell<u32>; PAGE_CACHE_LEN],
    /// Free chunks as (address, words), by size class.
    free: [Vec<(u64, usize)>; class(PAGE_WORDS) + 1],
    pub(crate) blocks: Blocks,
    pub(crate) cards: Cards,
    pub(crate) host: HostPayloads,
    pub(crate) weak: WeakState,
    /// Bytes of objects and their blocks, dead ones included until they are swept.
    used: usize,
    mapped: usize,
}

impl Default for OldSpace {
    fn default() -> Self {
        Self {
            pages: Vec::new(),
            large: BTreeMap::new(),
            starts: std::array::from_fn(|_| Cell::new(0)),
            page_cache: std::array::from_fn(|_| Cell::new(u32::MAX)),
            free: std::array::from_fn(|_| Vec::new()),
            blocks: Blocks::default(),
            cards: Cards::default(),
            host: HostPayloads::default(),
            weak: WeakState::default(),
            used: 0,
            mapped: 0,
        }
    }
}

impl OldSpace {
    pub(crate) fn used_bytes(&self) -> usize {
        self.used
    }

    pub(crate) fn mapped_bytes(&self) -> usize {
        self.mapped
    }

    /// Counts a block that was added, or, below 0, one that was removed.
    pub(crate) fn count_block(&mut self, bytes: isize) {
        self.used = self.used.checked_add_signed(bytes).expect("a block that was counted");
        self.mapped = self.mapped.checked_add_signed(bytes).expect("a block that was counted");
    }

    /// Room for an object of `words` words. The caller writes its header before anything walks the page.
    pub(crate) fn alloc(&mut self, words: usize) -> Result<u64, OutOfMemory> {
        let addr = if words * 8 > LARGE_BYTES {
            let mut space = Space::new(words)?;
            let addr = space.start();
            space.set_start(addr);
            self.mapped += words * 8;
            self.large.insert(addr, space);
            addr
        } else {
            let (addr, found) = match self.take(words) {
                Some(chunk) => chunk,
                None => self.map_page()?,
            };
            self.give(addr + words as u64 * 8, found - words);
            let idx = self.find_page_index(addr).expect("a free chunk is in a page");
            self.pages[idx].set_start(addr);
            addr
        };
        self.used += words * 8;
        Ok(addr)
    }

    #[inline]
    fn find_page_index(&self, addr: u64) -> Option<usize> {
        let pslot = &self.page_cache[((addr >> PAGE_SHIFT) as usize) & (PAGE_CACHE_LEN - 1)];
        let cached = pslot.get() as usize;
        if let Some(page) = self.pages.get(cached) {
            if page.contains(addr) {
                return Some(cached);
            }
        }
        let pos = self.pages.partition_point(|p| p.start() <= addr);
        let idx = pos.checked_sub(1)?;
        if self.pages[idx].contains(addr) {
            pslot.set(idx as u32);
            return Some(idx);
        }
        None
    }

    /// Whether an object starts at `addr`, which may be any number. One that is dead and not yet swept counts.
    pub(crate) fn is_start(&self, addr: u64) -> bool {
        let idx = (((addr >> 4) ^ (addr >> 14)) as usize) & (STARTS_CACHE_LEN - 1);
        let slot = &self.starts[idx];
        if addr != 0 && slot.get() == addr {
            return true;
        }
        let found = self
            .find_page_index(addr)
            .is_some_and(|i| self.pages[i].is_start(addr))
            || (!self.large.is_empty()
                && self
                    .large
                    .range(..=addr)
                    .next_back()
                    .is_some_and(|(_, block)| block.is_start(addr)));
        if found {
            slot.set(addr);
        }
        found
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
        let pos = self.pages.partition_point(|p| p.start() < addr);
        self.pages.insert(pos, page);
        self.page_cache.fill_with(|| Cell::new(u32::MAX));
        self.mapped += PAGE_BYTES;
        Ok((addr, PAGE_WORDS))
    }

    /// Frees every object without a mark and clears the marks. Pages and mappings with nothing left are returned
    /// to the system. `poison` overwrites the freed memory. Returns the bytes of the freed objects.
    pub(crate) fn sweep(&mut self, poison: bool) -> usize {
        // Invalidate before clearing any start bit or releasing any mapping.
        self.starts.fill_with(Cell::default);
        self.page_cache.fill_with(|| Cell::new(u32::MAX));
        let before = self.used;
        let blocks = self.blocks.sweep();
        self.count_block(-(blocks as isize));
        self.host.sweep();
        self.weak.sweep();
        self.cards.sweep();
        self.free.iter_mut().for_each(Vec::clear);
        let mut large = std::mem::take(&mut self.large);
        large.retain(|_, space| {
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
        pages.retain_mut(|page| self.sweep_page(page, poison));
        self.pages = pages;
        before - self.used
    }

    /// Returns false when the page is empty.
    fn sweep_page(&mut self, page: &mut Space, poison: bool) -> bool {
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
                page.clear_start(at);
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

    /// Visits the shape word of every live old-space object of `kind`.
    pub(crate) fn for_each_live_shape(&self, kind: u16, visit: &mut impl FnMut(u64)) {
        for page in &self.pages {
            let end = page.start() + PAGE_BYTES as u64;
            let mut at = page.start();
            while at < end {
                // SAFETY: `at` is the first word of an object or a free chunk, and they fill the page.
                let header = unsafe { space::read(at) };
                if header & FREE != 0 {
                    at += header_slots(header) as u64 * 8;
                    continue;
                }
                if crate::header_kind(header) == kind {
                    // SAFETY: every object starts with a header word followed by its shape word at `at + 8`.
                    visit(unsafe { space::read(at + 8) });
                }
                at += (HEADER_WORDS + header_slots(header)) as u64 * 8;
            }
        }
        for space in self.large.values() {
            let at = space.start();
            // SAFETY: `at` is the header word of a live large object.
            let header = unsafe { space::read(at) };
            if crate::header_kind(header) == kind {
                // SAFETY: every object starts with a header word followed by its shape word at `at + 8`.
                visit(unsafe { space::read(at + 8) });
            }
        }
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
