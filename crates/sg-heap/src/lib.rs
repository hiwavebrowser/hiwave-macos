//! sg-heap: the managed heap (SG1, see docs/design/SG1-VALUES-HEAP.md sections 4 to 6 and 8).
//!
//! A copying nursery in front of an old space. Objects move, so callers hold a [`Local`], an index into a stack of
//! root slots that the collector rewrites. A caller that keeps values of its own, addresses included, hands them
//! over as a [`RootSource`] and reaches objects through checked methods that take any bits (`raw.rs`). The old
//! space is collected by mark-sweep; objects in it stay where they are.
//!
//! This crate and the executable-memory module are the only places unsafe code is allowed; each use carries a
//! SAFETY comment and runs under the collector's stress mode.
#![deny(unsafe_op_in_unsafe_fn)]

mod bytes;
mod cards;
mod handles;
mod host;
mod old;
mod raw;
mod space;
mod value;
mod weak;

pub use bytes::{BorrowedGuard, BorrowedSpan, BytesInfo};
pub use handles::{Escapable, Local, Scope};
pub use raw::{PropRead, PropReadResult, PropWrite, RootSource};
pub use value::{BIGINT, OBJECT, STRING, SYMBOL};

use old::OldSpace;
use raw::Loans;
use space::Space;
use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::rc::Rc;

/// A 64-bit value the heap can store: an immediate, or a pointer to a heap object.
///
/// The collector knows the encoding only through this trait. `sg_value::Value` implements it, in `value.rs`.
///
/// # Safety
///
/// The heap dereferences what `addr` returns, so for every `kind` and every `a` that is a multiple of 8 below
/// 2^48: `from_bits(w.bits())` is `w`; `pointer(kind, a).addr()` is `Some(a)`; and `EMPTY.addr()` is `None`.
/// Every method is a pure function of its arguments: it never panics, never calls back into the heap, and gives
/// the same answer for the same bits.
pub unsafe trait Word: Copy {
    /// What a new object's slots hold (`undefined`).
    const EMPTY: Self;
    fn bits(self) -> u64;
    fn from_bits(bits: u64) -> Self;
    /// A pointer to the object at `addr`, whose header holds `kind`.
    fn pointer(kind: u16, addr: u64) -> Self;
    /// The object's address, or `None` for an immediate.
    fn addr(self) -> Option<u64>;
}

/// Why an allocation failed. The heap is still usable; the caller decides what to throw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfMemory;

/// The most slots one object can have (1 GiB of them).
pub const MAX_SLOTS: u32 = 1 << 27;

/// Heap sizes and the stress mode.
#[derive(Clone, Copy, Debug)]
pub struct Config {
    /// Bytes in each of the two nursery semispaces.
    pub nursery_bytes: usize,
    /// Allocation fails when a full collection leaves the old space holding more memory than this, the holes in
    /// its pages included. A scavenge may pass it by what it promotes.
    pub max_old_bytes: usize,
    /// The most that the maximums of all bytes objects may come to, those of dead ones included until they are swept. A
    /// maximum takes no memory. At most 2^62.
    pub max_all_maximums: u64,
    /// The most bytes held in external buffer blocks at once (counted apart from the JS heap's own objects).
    pub max_external_bytes: usize,
    /// The old space is first collected when it holds this much. After that, at twice what the last collection
    /// kept, and never below this.
    pub first_old_collection_bytes: usize,
    /// Collect every space before every Nth allocation, and poison what is freed; 0 is off.
    pub stress: u32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            nursery_bytes: 4 << 20,
            max_old_bytes: 4 << 30,
            max_all_maximums: 1 << 40,
            max_external_bytes: 1 << 30,
            first_old_collection_bytes: 16 << 20,
            stress: 0,
        }
    }
}

/// Collector work since the heap was made. The names match `sg-bench`'s `GcCounters`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub allocations: u64,
    pub allocated_bytes: u64,
    pub collections_young: u64,
    pub collections_old: u64,
    /// Bytes copied to the other semispace.
    pub bytes_copied: u64,
    /// Bytes moved to the old space.
    pub bytes_promoted: u64,
    /// Bytes marked live by old collections, young objects included.
    pub bytes_traced: u64,
    /// Bytes of dead objects in the old space that its collections freed.
    pub bytes_swept: u64,
    /// The most bytes any one collection kept alive.
    pub peak_survivor_bytes: u64,
}

/// Header word, then the shape word, then the slots.
const HEADER_WORDS: usize = 2;
/// Objects above this many bytes are allocated in the old space, in a mapping of their own.
const LARGE_BYTES: usize = 64 << 10;
const PAGE_BYTES: usize = 256 << 10;
/// Written over a semispace after a scavenge in stress mode. As a header it has the forwarding bit set.
const POISON: u64 = 0xDEAD_BEEF_DEAD_BEEF;

/// Header bits: forwarded (the rest is the new address), then "survived one scavenge", then "in the remembered
/// set", then "marked", which is set only while a collection runs, then "data": the slots are not values, so the
/// collector does not read them, then "bytes": as "data", but only `bytes.rs` reads and writes them. `old.rs` has one
/// more. The kind is bits 16 to 31 and the slot count bits 32 to 63.
const FORWARDED: u64 = 1;
const AGED: u64 = 1 << 1;
const REMEMBERED: u64 = 1 << 2;
const MARKED: u64 = 1 << 3;
const DATA: u64 = 1 << 5;
const BYTES: u64 = 1 << 6;
const HOST: u64 = 1 << 7;
const WEAK: u64 = 1 << 8;
const EPHEMERON: u64 = 1 << 9;
const WEAK_YOUNG: u64 = 1 << 10;
const WEAK_NOTIFY: u64 = 1 << 11;
const WEAK_CLEARED: u64 = 1 << 12;
const CARDS: u64 = 1 << 13;
const BORROWED: u64 = 1 << 14;
/// Object has been used as a `[[Prototype]]` (or sits on a cached prototype chain); mutations
/// to its own properties or prototype must bump `shape_epoch` to invalidate prototype ICs.
const PROTO_HOLDER: u64 = 1 << 15;
pub const HEADER_PROTO_HOLDER_BIT: u32 = 15;

const fn header(kind: u16, slots: u32) -> u64 {
    (slots as u64) << 32 | (kind as u64) << 16
}

const fn header_kind(header: u64) -> u16 {
    (header >> 16) as u16
}

const fn header_slots(header: u64) -> usize {
    (header >> 32) as usize
}

/// How many of the object's slots the collector reads.
const fn value_slots(header: u64) -> usize {
    if header & (DATA | BYTES) != 0 {
        0
    } else {
        header_slots(header)
    }
}

/// Direct-mapped L1-resident cache of verified live object start addresses (nursery + old space).
/// Cleared on every `scavenge()` and `collect()`. 8192 × 8 B = 64 KiB (fits inside M-series 128 KiB L1d).
const HEAP_STARTS_CACHE_LEN: usize = 8192;

#[inline(always)]
pub(crate) const fn starts_cache_idx(addr: u64) -> usize {
    (((addr >> 4) ^ (addr >> 17)) as usize) & (HEAP_STARTS_CACHE_LEN - 1)
}

/// One thread's heap. It is neither `Send` nor `Sync`.
pub struct Heap<W: Word> {
    /// The semispace that allocates, and the empty one a scavenge copies into.
    active: RefCell<Space>,
    idle: RefCell<Space>,
    /// Cached bounds of `active` so `is_young` and JIT write-barrier checks avoid `RefCell::borrow`.
    active_start: Cell<u64>,
    active_end: Cell<u64>,
    /// L1-resident direct-mapped cache of live object starts across both nursery and old space.
    starts_cache: Box<[Cell<u64>; HEAP_STARTS_CACHE_LEN]>,
    old: RefCell<OldSpace>,
    /// The old space is collected before an allocation once it holds more than this.
    collect_at: Cell<usize>,
    /// Root slots. Every pointer in here is to a live object of this heap.
    roots: RefCell<Vec<W>>,
    /// Roots kept outside the heap. Unlike `roots`, what they hold is checked before it is followed.
    outside: RefCell<Option<Rc<dyn RootSource<W>>>>,
    /// Set while the collector runs: headers are not all headers then.
    collecting: Cell<bool>,
    lent: Loans,
    /// Open scopes; only the innermost may add roots.
    depth: Cell<usize>,
    /// Old objects that may point into the nursery, each once (its `REMEMBERED` bit is set).
    remembered: RefCell<Vec<u64>>,
    /// Large old objects (`value_slots > CARD_SLOTS`) with dirty cards in `OldSpace::cards` (`CARDS` bit set).
    remembered_cards: RefCell<Vec<u64>>,
    /// Old weak cells whose weak slot 0 may point into the nursery (`WEAK_YOUNG` bit set).
    weak_young: RefCell<Vec<u64>>,
    /// Old ephemerons with any slot that may point into the nursery (`WEAK_YOUNG` bit set).
    ephemeron_young: RefCell<Vec<u64>>,
    /// Total old-space slots scanned via remembered objects and dirty cards across all scavenges.
    remembered_slots_scanned: Cell<u64>,
    counters: Cell<Counters>,
    config: Config,
    until_stress: Cell<u32>,
    not_send: PhantomData<*mut ()>,
}

impl<W: Word> Heap<W> {
    /// Panics if the nursery cannot be allocated.
    pub fn new(config: Config) -> Self {
        assert!(config.max_all_maximums <= 1 << 62, "more than can be counted");
        let words = (config.nursery_bytes / 8).max(HEADER_WORDS);
        let semispace = || RefCell::new(Space::new(words).expect("no memory for the nursery"));
        let active = semispace();
        let (active_start, active_end) = {
            let s = active.borrow();
            (s.start(), s.end())
        };
        Heap {
            active,
            idle: semispace(),
            active_start: Cell::new(active_start),
            active_end: Cell::new(active_end),
            starts_cache: Box::new(std::array::from_fn(|_| Cell::new(0))),
            old: RefCell::default(),
            collect_at: Cell::new(config.first_old_collection_bytes),
            roots: RefCell::new(Vec::new()),
            outside: RefCell::new(None),
            collecting: Cell::new(false),
            lent: Loans::default(),
            depth: Cell::new(0),
            remembered: RefCell::new(Vec::new()),
            remembered_cards: RefCell::new(Vec::new()),
            weak_young: RefCell::new(Vec::new()),
            ephemeron_young: RefCell::new(Vec::new()),
            remembered_slots_scanned: Cell::new(0),
            counters: Cell::new(Counters::default()),
            config,
            until_stress: Cell::new(config.stress),
            not_send: PhantomData,
        }
    }

    pub fn counters(&self) -> Counters {
        self.counters.get()
    }

    /// Total old-space slots scanned via the remembered set and dirty cards across all young scavenges.
    pub fn remembered_slots_scanned(&self) -> u64 {
        self.remembered_slots_scanned.get()
    }

    /// Bytes in use in every space, garbage included.
    pub fn used_bytes(&self) -> usize {
        self.active.borrow().used_bytes() + self.old.borrow().used_bytes()
    }

    /// Bytes of memory the old space has from the system, free chunks included.
    pub fn old_mapped_bytes(&self) -> usize {
        self.old.borrow().mapped_bytes()
    }

    /// Visits the shape word of every live object of `kind` across the nursery and old space.
    ///
    /// Callers sweeping external shape tables should call this immediately after [`Heap::collect`] (or at a safe
    /// point) so dead objects are not treated as live.
    pub fn for_each_live_shape(&self, kind: u16, mut visit: impl FnMut(u64)) {
        assert!(!self.collecting.get(), "shape walk during a collection");
        let active = self.active.borrow();
        let mut at = active.start();
        while at < active.top() {
            // SAFETY: `at` is the header word of an object placed sequentially in the active semispace.
            let header = unsafe { space::read(at) };
            if active.is_start(at) && header_kind(header) == kind {
                // SAFETY: every live object has a shape word at `at + 8`.
                visit(unsafe { space::read(at + 8) });
            }
            at += (HEADER_WORDS + header_slots(header)) as u64 * 8;
        }
        drop(active);
        self.old.borrow().for_each_live_shape(kind, &mut visit);
    }

    /// Fast-path nursery allocation for plain JS objects/arrays when no collection or stress GC is due.
    /// Returns `None` if nursery lacks room, stress GC is active, or the old-space threshold is exceeded,
    /// so callers fall back to the full `Scope::alloc` path.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn alloc_nursery_object_fast(
        &self,
        kind: u16,
        slots: u32,
        shape_word: u64,
        proto_slot: u32,
        proto: W,
        extra_inits: &[(u32, W)],
    ) -> Option<W> {
        if self.collecting.get()
            || self.config.stress != 0
            || self.old.borrow().used_bytes() > self.collect_at.get()
        {
            return None;
        }
        self.lent.assert_none("allocation");
        let words = HEADER_WORDS + slots as usize;
        if words * 8 > LARGE_BYTES {
            return None;
        }
        let addr = self.active.borrow_mut().bump(words)?;
        let mut counters = self.counters.get();
        counters.allocations += 1;
        counters.allocated_bytes += words as u64 * 8;
        self.counters.set(counters);
        // SAFETY: `bump` returned `words` unused words at `addr` inside the active nursery semispace.
        // Because the new object is young, storing `proto`/`extra_inits` needs no generational write barrier.
        unsafe {
            space::write(addr, header(kind, slots));
            space::write(addr + 8, shape_word);
            let empty = W::EMPTY.bits();
            for i in HEADER_WORDS..words {
                space::write(addr + i as u64 * 8, empty);
            }
            debug_assert!((proto_slot as usize) < slots as usize);
            space::write(addr + (HEADER_WORDS + proto_slot as usize) as u64 * 8, proto.bits());
            for &(slot, val) in extra_inits {
                debug_assert!((slot as usize) < slots as usize);
                space::write(addr + (HEADER_WORDS + slot as usize) as u64 * 8, val.bits());
            }
        }
        self.record_start(addr);
        Some(W::pointer(kind, addr))
    }

    /// Fast-path nursery bump allocation for a closure environment (`slot 0 = outer`, `1..slots = fill`).
    /// Returns `None` if nursery is full, too large, or GC is due so the caller falls back to `Scope::alloc`.
    #[inline]
    pub fn alloc_nursery_env_fast(&self, kind: u16, slots: u32, outer: W, fill: W) -> Option<W> {
        if self.collecting.get()
            || self.config.stress != 0
            || self.old.borrow().used_bytes() > self.collect_at.get()
        {
            return None;
        }
        self.lent.assert_none("allocation");
        let words = HEADER_WORDS + slots as usize;
        if slots == 0 || words * 8 > LARGE_BYTES {
            return None;
        }
        let addr = self.active.borrow_mut().bump(words)?;
        let mut counters = self.counters.get();
        counters.allocations += 1;
        counters.allocated_bytes += words as u64 * 8;
        self.counters.set(counters);
        // SAFETY: `bump` returned `words` unused words inside the active nursery semispace; young writes need no WB.
        unsafe {
            space::write(addr, header(kind, slots));
            space::write(addr + 8, 0);
            space::write(addr + HEADER_WORDS as u64 * 8, outer.bits());
            let fill_bits = fill.bits();
            for i in (HEADER_WORDS + 1)..words {
                space::write(addr + i as u64 * 8, fill_bits);
            }
        }
        self.record_start(addr);
        Some(W::pointer(kind, addr))
    }

    /// Fast-path nursery bump allocation for a dense elements backing array (`[len, present, args...]`).
    /// Returns `None` if nursery is full, too large, or GC is due so the caller falls back to `Scope::alloc`.
    #[inline]
    pub fn alloc_nursery_dense_elements_fast(
        &self,
        kind: u16,
        args: &[Cell<W>],
        len_word: W,
    ) -> Option<W> {
        if self.collecting.get()
            || self.config.stress != 0
            || self.old.borrow().used_bytes() > self.collect_at.get()
        {
            return None;
        }
        self.lent.assert_none("allocation");
        let slots = u32::try_from(2usize.checked_add(args.len())?).ok()?;
        let words = HEADER_WORDS + slots as usize;
        if words * 8 > LARGE_BYTES {
            return None;
        }
        let addr = self.active.borrow_mut().bump(words)?;
        let mut counters = self.counters.get();
        counters.allocations += 1;
        counters.allocated_bytes += words as u64 * 8;
        self.counters.set(counters);
        // SAFETY: `bump` returned `words` unused words inside the active nursery; young writes need no WB.
        unsafe {
            space::write(addr, header(kind, slots));
            space::write(addr + 8, 0);
            space::write(addr + HEADER_WORDS as u64 * 8, len_word.bits());
            space::write(addr + (HEADER_WORDS + 1) as u64 * 8, len_word.bits());
            for (i, cell) in args.iter().enumerate() {
                space::write(addr + (HEADER_WORDS + 2 + i) as u64 * 8, cell.get().bits());
            }
        }
        self.record_start(addr);
        Some(W::pointer(kind, addr))
    }

    /// Allocates an object and returns its address. Its slots are `EMPTY`, or zero when `sort` is `DATA` or `BYTES`
    /// and not 0. An `old` one starts in the old space and so never moves. May collect.
    fn alloc_raw(&self, kind: u16, slots: u32, sort: u64, old: bool) -> Result<u64, OutOfMemory> {
        assert!(!self.collecting.get(), "allocation during a collection");
        self.lent.assert_none("allocation");
        let words = HEADER_WORDS + slots as usize;
        if slots > MAX_SLOTS {
            return Err(OutOfMemory);
        }
        self.make_room(if words * 8 > LARGE_BYTES { words * 8 } else { 0 })?;
        let addr = if old { self.old.borrow_mut().alloc(words)? } else { self.bump(words)? };
        let mut counters = self.counters.get();
        counters.allocations += 1;
        counters.allocated_bytes += words as u64 * 8;
        self.counters.set(counters);
        // SAFETY: `bump` or `OldSpace::alloc` returned `words` unused words at `addr`, inside a space this heap owns.
        unsafe {
            space::write(addr, header(kind, slots) | sort);
            space::write(addr + 8, 0);
            if sort & (DATA | BYTES) != 0 {
                let start = addr + HEADER_WORDS as u64 * 8;
                std::ptr::write_bytes(std::ptr::with_exposed_provenance_mut::<u64>(start as usize), 0, slots as usize);
            } else {
                let empty = W::EMPTY.bits();
                for i in HEADER_WORDS..words {
                    space::write(addr + i as u64 * 8, empty);
                }
            }
        }
        self.record_start(addr);
        Ok(addr)
    }

    #[inline(always)]
    pub(crate) fn record_start(&self, addr: u64) {
        self.starts_cache[starts_cache_idx(addr)].set(addr);
    }

    fn clear_starts_cache(&self) {
        for slot in self.starts_cache.iter() {
            slot.set(0);
        }
    }

    /// Collects if it is time to, or if `large` bytes with a mapping of their own would not fit under the limit
    /// otherwise.
    fn make_room(&self, large: usize) -> Result<(), OutOfMemory> {
        if self.stress_due() || self.old.borrow().used_bytes() > self.collect_at.get() {
            self.collect();
        }
        if self.over_limit(large) {
            self.collect();
            if self.over_limit(large) {
                return Err(OutOfMemory);
            }
        }
        Ok(())
    }

    /// Whether the old space holds more memory than its limit, or would with `large` bytes more. Mapped memory, not
    /// live bytes: nothing compacts yet, so a page with one live object is held whole.
    fn over_limit(&self, large: usize) -> bool {
        self.old.borrow().mapped_bytes().saturating_add(large) > self.config.max_old_bytes
    }

    /// Forces no collection until [`Heap::begin_stress`]. The fast paths stay closed, as `Config::stress` is not zero.
    #[cfg(feature = "hold-stress")]
    pub fn hold_stress(&self) {
        self.until_stress.set(u32::MAX);
    }

    /// Forces the next collection at the `Config::stress`th allocation from here.
    #[cfg(feature = "hold-stress")]
    pub fn begin_stress(&self) {
        self.until_stress.set(self.config.stress);
    }

    fn stress_due(&self) -> bool {
        if self.config.stress == 0 {
            return false;
        }
        let left = self.until_stress.get() - 1;
        self.until_stress.set(if left == 0 { self.config.stress } else { left });
        left == 0
    }

    fn bump(&self, words: usize) -> Result<u64, OutOfMemory> {
        if words * 8 > LARGE_BYTES || words > self.active.borrow().words() {
            return self.old.borrow_mut().alloc(words);
        }
        if let Some(addr) = self.active.borrow_mut().bump(words) {
            return Ok(addr);
        }
        self.scavenge();
        // Survivors can fill the new semispace; the object is then old from birth.
        let addr = self.active.borrow_mut().bump(words);
        addr.map_or_else(|| self.old.borrow_mut().alloc(words), Ok)
    }

    /// The shape word of a live object (validated by a handle or `object_at`).
    #[inline(always)]
    pub(crate) fn shape_raw(&self, object: u64) -> u64 {
        // SAFETY: `object` is a live object address; its second word is always its shape word.
        unsafe { space::read(object + 8) }
    }

    /// Writes the shape word of a live object (validated by a handle or `object_at`).
    #[inline(always)]
    pub(crate) fn set_shape_raw(&self, object: u64, shape: u64) {
        // SAFETY: `object` is a live object address; its second word is always its shape word.
        unsafe { space::write(object + 8, shape) }
    }

    /// Active nursery address range `[start, end)` for fast young-pointer checks.
    #[inline(always)]
    pub fn active_nursery_range(&self) -> (u64, u64) {
        (self.active_start.get(), self.active_end.get())
    }

    /// The header of an object that no collection has freed.
    #[inline]
    fn header_of(&self, addr: u64) -> u64 {
        // SAFETY: `addr` comes from a handle's root slot, which the collector keeps pointing at a live object; from
        // the collector while it visits objects; or from `object_at`, which has found an object's start there.
        let header = unsafe { space::read(addr) };
        debug_assert_eq!(header & FORWARDED, 0, "a root slot points at an object that has moved");
        header
    }

    /// The address of value slot `index` of a live object; panics past the end.
    #[inline]
    fn slot(&self, object: u64, index: u32) -> u64 {
        let slots = value_slots(self.header_of(object));
        assert!((index as usize) < slots, "slot {index} of an object with {slots}");
        object + (HEADER_WORDS as u64 + u64::from(index)) * 8
    }

    #[inline]
    fn load_raw(&self, object: u64, index: u32) -> W {
        let slot = self.slot(object, index);
        // SAFETY: `slot` checked the index, and slots always hold the bits of a `W`.
        W::from_bits(unsafe { space::read(slot) })
    }

    /// The only way a value gets into an object after it is allocated, so the only write barrier.
    #[inline]
    fn store_raw(&self, object: u64, index: u32, value: W) {
        let header = self.header_of(object);
        let slots = value_slots(header);
        assert!((index as usize) < slots, "slot {index} of an object with {slots}");
        let slot = object + (HEADER_WORDS as u64 + u64::from(index)) * 8;
        // SAFETY: `slots` checked the index.
        unsafe { space::write(slot, value.bits()) };
        if header & EPHEMERON != 0 || (header & WEAK != 0 && index == 0) {
            self.store_raw_special(object, header, index, value);
            return;
        }
        let Some(target) = value.addr() else { return };
        let start = self.active_start.get();
        let end = self.active_end.get();
        if target >= start && target < end && !(object >= start && object < end) {
            self.record_remembered(object, header, slots, index);
        }
    }

    #[cold]
    #[inline(never)]
    fn store_raw_special(&self, object: u64, header: u64, index: u32, value: W) {
        let start = self.active_start.get();
        let end = self.active_end.get();
        if header & EPHEMERON != 0 {
            let Some(target) = value.addr() else { return };
            if target >= start && target < end && header & WEAK_YOUNG == 0 {
                // SAFETY: `object` is live, and its header is its first word.
                unsafe { space::write(object, header | WEAK_YOUNG) };
                self.ephemeron_young.borrow_mut().push(object);
            }
            return;
        }
        if header & WEAK != 0 && index == 0 {
            let mut next = header & !WEAK_CLEARED;
            let young = value.addr().is_some_and(|t| t >= start && t < end);
            if young && next & WEAK_YOUNG == 0 {
                next |= WEAK_YOUNG;
                self.weak_young.borrow_mut().push(object);
            }
            if next != header {
                // SAFETY: `object` is live, and its header is its first word.
                unsafe { space::write(object, next) };
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn record_remembered(&self, object: u64, header: u64, slots: usize, index: u32) {
        if slots > cards::CARD_SLOTS {
            self.old.borrow_mut().cards.mark(object, slots, index as usize);
            if header & CARDS == 0 {
                // SAFETY: `object` is live, and its header is its first word.
                unsafe { space::write(object, header | CARDS) };
                self.remembered_cards.borrow_mut().push(object);
            }
        } else if header & REMEMBERED == 0 {
            // SAFETY: `object` is live, and its header is its first word.
            unsafe { space::write(object, header | REMEMBERED) };
            self.remembered.borrow_mut().push(object);
        }
    }

    /// Collects everything: a scavenge, then a mark-sweep of the old space.
    pub fn collect(&self) {
        self.scavenge();
        let guard = AbortOnUnwind;
        self.collecting.set(true);
        let (traced, unresolved_ephemerons) = self.mark();
        self.finish_weak_mark(unresolved_ephemerons);
        // A dead holder's memory is about to be free: nothing may scan it again.
        self.remembered.borrow_mut().retain(|&object| self.is_marked(object));
        self.remembered_cards.borrow_mut().retain(|&object| self.is_marked(object));
        self.weak_young.borrow_mut().retain(|&object| self.is_marked(object) && self.header_of(object) & WEAK_YOUNG != 0);
        self.ephemeron_young
            .borrow_mut()
            .retain(|&object| self.is_marked(object) && self.header_of(object) & WEAK_YOUNG != 0);
        self.unmark_nursery();
        self.clear_starts_cache();
        let mut old = self.old.borrow_mut();
        let swept = old.sweep(self.config.stress != 0);
        // Double the threshold for normal heaps, but cap headroom at 48 MiB so large
        // streaming workloads (e.g. MSE video ArrayBuffers) do not accumulate hundreds of
        // MiB of dead external buffers before the next mark-sweep.
        const MAX_OLD_GC_HEADROOM: usize = 48 << 20;
        let used = old.used_bytes();
        let next_collect = used.saturating_add(used.min(MAX_OLD_GC_HEADROOM));
        self.collect_at
            .set(self.config.first_old_collection_bytes.max(next_collect));

        let mut counters = self.counters.get();
        counters.collections_old += 1;
        counters.bytes_traced += traced;
        counters.bytes_swept += swept as u64;
        counters.peak_survivor_bytes = counters.peak_survivor_bytes.max(traced);
        self.counters.set(counters);
        self.collecting.set(false);
        std::mem::forget(guard);
    }

    /// Marks everything the roots reach (including ephemeron fixpoint), in every space, and returns its bytes plus
    /// marked ephemerons whose keys remained unmarked.
    fn mark(&self) -> (u64, Vec<u64>) {
        let mut found: Vec<u64> = Vec::new();
        let mut pending_ephemerons: Vec<u64> = Vec::new();
        let mut bytes = 0;
        // Borrowed for writing although nothing is written: a shared borrow would let `Scope::get` through.
        let roots = self.roots.borrow_mut();
        for root in roots.iter() {
            bytes += mark_target(*root, &mut found);
        }
        if let Some(outside) = self.outside.borrow().as_ref() {
            outside.visit(&mut |value| {
                if let Some(object) = value.addr() {
                    let known = self.active.borrow().is_start(object) || self.old.borrow().is_start(object);
                    assert!(known, "an outside root points at no object");
                    assert_tag(value, object, self.header_of(object));
                    bytes += mark_target(value, &mut found);
                }
                value
            });
        }
        bytes += self.drain_found(&mut found, &mut pending_ephemerons);
        loop {
            let mut progress = false;
            let mut still_pending = Vec::new();
            for eph in pending_ephemerons {
                let header = self.header_of(eph);
                let slots = header_slots(header) as u64;
                // SAFETY: `eph` is a live marked ephemeron with at least 2 slots.
                let key = W::from_bits(unsafe { space::read(eph + HEADER_WORDS as u64 * 8) });
                if key.addr().is_some_and(|addr| self.is_marked(addr)) {
                    for i in 1..slots {
                        // SAFETY: slot `i` is inside a live ephemeron.
                        let value = W::from_bits(unsafe { space::read(eph + (HEADER_WORDS as u64 + i) * 8) });
                        bytes += mark_target(value, &mut found);
                    }
                    progress = true;
                } else {
                    still_pending.push(eph);
                }
            }
            pending_ephemerons = still_pending;
            if !progress {
                break;
            }
            bytes += self.drain_found(&mut found, &mut pending_ephemerons);
        }
        (bytes, pending_ephemerons)
    }

    fn drain_found(&self, found: &mut Vec<u64>, pending_ephemerons: &mut Vec<u64>) -> u64 {
        let mut bytes = 0;
        while let Some(object) = found.pop() {
            let header = self.header_of(object);
            if header & EPHEMERON != 0 {
                pending_ephemerons.push(object);
                continue;
            }
            let first = if header & WEAK != 0 { 1 } else { 0 };
            let slots = value_slots(header) as u64;
            for i in first..slots {
                // SAFETY: the slot is inside a live object, and slots always hold the bits of a `W`.
                let value = W::from_bits(unsafe { space::read(object + (HEADER_WORDS as u64 + i) * 8) });
                bytes += mark_target(value, found);
            }
        }
        bytes
    }

    fn is_marked(&self, object: u64) -> bool {
        self.header_of(object) & MARKED != 0
    }

    /// The scavenge left the nursery's objects in a row from its start. One that was not marked was kept only by a
    /// dead old object, and may point at memory the sweep is about to free: it stops being an object here.
    fn unmark_nursery(&self) {
        let mut active = self.active.borrow_mut();
        let mut object = active.start();
        while object < active.top() {
            let header = self.header_of(object);
            // SAFETY: `object` is the header of an object in the nursery.
            unsafe { space::write(object, header & !MARKED) };
            if header & MARKED == 0 {
                active.clear_start(object);
            }
            object += (HEADER_WORDS + header_slots(header)) as u64 * 8;
        }
    }

    /// Collects the nursery: copies what the roots and the remembered set reach, promoting second survivors.
    /// Aborts the process if there is no memory to promote into: half the objects have moved by then.
    pub fn scavenge(&self) {
        assert!(!self.collecting.get(), "a collection during a collection");
        self.lent.assert_none("a collection");
        let guard = AbortOnUnwind;
        self.collecting.set(true);
        let from = self.active.borrow();
        let mut to = self.idle.borrow_mut();
        let mut pass = Scavenge {
            heap: self,
            from: &from,
            to: &mut to,
            promoted: Vec::new(),
            copied_bytes: 0,
            promoted_bytes: 0,
            remembered_slots_scanned: 0,
        };
        for root in self.roots.borrow_mut().iter_mut() {
            *root = pass.forward(*root);
        }
        if let Some(outside) = self.outside.borrow().as_ref() {
            // Held so that every handle method fails on its own borrow while the source has control: a store
            // made now would be measured against the semispace that is being left, and miss the write barrier.
            let _handles = self.roots.borrow_mut();
            let to_start = pass.to.start();
            let to_end = pass.to.end();
            let in_to = |v: W| v.addr().is_some_and(|a| a >= to_start && a < to_end);
            outside.visit_young(&in_to, &mut |value| {
                let Some(object) = value.addr() else { return value };
                let moved = if pass.from.contains(object) {
                    assert!(pass.from.is_start(object), "an outside root points at no object");
                    pass.forward(value)
                } else {
                    let known = pass.to.is_start(object) || self.old.borrow().is_start(object);
                    assert!(known, "an outside root points at no object");
                    value
                };
                // The tag is checked after the move: before it, the old header may be a forwarding word.
                let new = moved.addr().expect("a pointer stays one");
                assert_tag(value, object, self.header_of(new));
                moved
            });
        }
        let mut remembered = self.remembered.take();
        remembered.retain(|&object| pass.scan_remembered(object));
        let mut card_bits = self.old.borrow_mut().cards.take_all();
        let mut remembered_cards = self.remembered_cards.take();
        remembered_cards.retain(|&object| cards::scan_dirty_cards(&mut pass, &mut card_bits, object));
        let mut scan = pass.to.start();
        let drain_scavenge = |pass: &mut Scavenge<'_, W>,
                              scan: &mut u64,
                              remembered: &mut Vec<u64>,
                              card_bits: &mut std::collections::BTreeMap<u64, Vec<u64>>,
                              remembered_cards: &mut Vec<u64>| loop {
            if *scan < pass.to.top() {
                *scan = pass.scan(*scan).0;
            } else if let Some(object) = pass.promoted.pop() {
                cards::scan_promoted(pass, card_bits, remembered, remembered_cards, object);
            } else {
                break;
            }
        };
        drain_scavenge(&mut pass, &mut scan, &mut remembered, &mut card_bits, &mut remembered_cards);

        // Young ephemeron fixpoint: forward dependent values once their key is old or already forwarded.
        let mut pending_eph = self.ephemeron_young.take();
        let mut next_eph_young = Vec::new();
        loop {
            let mut progress = false;
            let mut still_pending = Vec::new();
            for eph in pending_eph {
                let header = self.header_of(eph);
                let slots = header_slots(header) as u64;
                // SAFETY: `eph` is an old-space ephemeron with at least 2 slots.
                let key = W::from_bits(unsafe { space::read(eph + HEADER_WORDS as u64 * 8) });
                let key_live = match key.addr() {
                    None => false,
                    Some(addr) if !pass.from.contains(addr) => true,
                    // SAFETY: `addr` was a live nursery object when this scavenge began.
                    Some(addr) => (unsafe { space::read(addr) } & FORWARDED) != 0,
                };
                if !key_live {
                    still_pending.push(eph);
                    continue;
                }
                let moved_key = pass.forward(key);
                // SAFETY: `eph` is live in old space; slot 0 is its key.
                unsafe { space::write(eph + HEADER_WORDS as u64 * 8, moved_key.bits()) };
                let mut young = moved_key.addr().is_some_and(|a| pass.to.contains(a));
                for i in 1..slots {
                    let slot = eph + (HEADER_WORDS as u64 + i) * 8;
                    // SAFETY: slot `i` is inside `eph`, and `forward` never moves old-space `eph`.
                    let v = pass.forward(W::from_bits(unsafe { space::read(slot) }));
                    unsafe { space::write(slot, v.bits()) };
                    young |= v.addr().is_some_and(|a| pass.to.contains(a));
                }
                if young {
                    next_eph_young.push(eph);
                } else {
                    // SAFETY: `eph` is live in old space.
                    unsafe { space::write(eph, self.header_of(eph) & !WEAK_YOUNG) };
                }
                progress = true;
            }
            pending_eph = still_pending;
            if !progress {
                break;
            }
            drain_scavenge(&mut pass, &mut scan, &mut remembered, &mut card_bits, &mut remembered_cards);
        }
        for eph in pending_eph {
            let header = self.header_of(eph);
            let slots = header_slots(header) as u64;
            for i in 0..slots {
                // SAFETY: clear unresolved ephemeron so no unforwarded nursery pointer remains.
                unsafe { space::write(eph + (HEADER_WORDS as u64 + i) * 8, W::EMPTY.bits()) };
            }
            // SAFETY: `eph` is live in old space.
            unsafe { space::write(eph, header & !WEAK_YOUNG) };
        }
        self.ephemeron_young.replace(next_eph_young);
        self.finish_weak_young(&mut pass);
        let (copied, promoted, scanned) = (pass.copied_bytes, pass.promoted_bytes, pass.remembered_slots_scanned);
        self.old.borrow_mut().cards.restore(card_bits);
        self.remembered.replace(remembered);
        self.remembered_cards.replace(remembered_cards);
        self.remembered_slots_scanned.set(self.remembered_slots_scanned.get() + scanned);

        let mut counters = self.counters.get();
        counters.collections_young += 1;
        counters.bytes_copied += copied;
        counters.bytes_promoted += promoted;
        counters.peak_survivor_bytes = counters.peak_survivor_bytes.max(copied + promoted);
        self.counters.set(counters);

        drop((from, to));
        self.active.swap(&self.idle);
        {
            let active = self.active.borrow();
            self.active_start.set(active.start());
            self.active_end.set(active.end());
        }
        self.clear_starts_cache();
        let mut idle = self.idle.borrow_mut();
        idle.reset();
        if self.config.stress != 0 {
            idle.fill(POISON);
        }
        self.collecting.set(false);
        std::mem::forget(guard);
    }
}

/// An outside root must carry the tag its object's kind gives, as a value passed to `object_at` must. `address` is
/// where the value pointed, and `header` is the object's, wherever it is now.
fn assert_tag<W: Word>(value: W, address: u64, header: u64) {
    assert!(W::pointer(header_kind(header), address).bits() == value.bits(), "an outside root has the wrong tag");
}

/// Marks the object `value` points at and adds it to `found`; its bytes, or 0 if there was nothing to do.
fn mark_target<W: Word>(value: W, found: &mut Vec<u64>) -> u64 {
    let Some(object) = value.addr() else { return 0 };
    // SAFETY: a pointer in a handle's slot or a live object's slot is to a live object, which starts with its
    // header. An outside root may be to a dead object that is not swept yet: it and all it points at are intact
    // until the sweep, which comes after the marking.
    let header = unsafe { space::read(object) };
    if header & MARKED != 0 {
        return 0;
    }
    // SAFETY: as above.
    unsafe { space::write(object, header | MARKED) };
    found.push(object);
    (HEADER_WORDS + header_slots(header)) as u64 * 8
}

/// Aborts if a panic unwinds through a collection. Forwarded or marked headers are left behind then, and a caller
/// that catches the panic would read the forwarded ones as slot counts.
struct AbortOnUnwind;

impl Drop for AbortOnUnwind {
    fn drop(&mut self) {
        eprintln!("sg-heap: panic during a collection, the heap is unusable");
        std::process::abort();
    }
}

/// One scavenge.
pub(crate) struct Scavenge<'a, W: Word> {
    heap: &'a Heap<W>,
    pub(crate) from: &'a Space,
    pub(crate) to: &'a mut Space,
    /// Promoted objects whose slots are not forwarded yet.
    promoted: Vec<u64>,
    copied_bytes: u64,
    promoted_bytes: u64,
    pub(crate) remembered_slots_scanned: u64,
}

impl<W: Word> Scavenge<'_, W> {
    /// `value`, pointing at the object's new place if the object was in the nursery. Moves it on first sight.
    pub(crate) fn forward(&mut self, value: W) -> W {
        let Some(old) = value.addr() else { return value };
        if !self.from.contains(old) {
            return value;
        }
        // SAFETY: a pointer in a handle's slot or a live object's slot is to an object that was live when this
        // scavenge began, and an outside root has been checked to be at an object's start, a dead one at most,
        // which is intact until this pass ends. So `old` is its header or the forwarding word written over it.
        let word = unsafe { space::read(old) };
        if word & FORWARDED != 0 {
            let new = word & !FORWARDED;
            // SAFETY: the forwarding word holds the address of the finished copy.
            return W::pointer(header_kind(unsafe { space::read(new) }), new);
        }
        let words = HEADER_WORDS + header_slots(word);
        let (new, header) = if word & AGED != 0 {
            let new = self.heap.old.borrow_mut().alloc(words).expect("memory to promote into");
            self.promoted.push(new);
            self.promoted_bytes += words as u64 * 8;
            (new, word & !AGED)
        } else {
            let new = self.to.bump(words).expect("survivors fit: both semispaces are the same size");
            self.copied_bytes += words as u64 * 8;
            (new, word | AGED)
        };
        // SAFETY: `old` is `words` words long, `new` is `words` fresh words in another space.
        unsafe {
            space::write(new, header);
            for i in 1..words as u64 {
                space::write(new + i * 8, space::read(old + i * 8));
            }
            space::write(old, new | FORWARDED);
        }
        W::pointer(header_kind(header), new)
    }

    /// Forwards every slot of a moved or old object. Returns the address after it, and whether it still points
    /// into the nursery.
    fn scan(&mut self, object: u64) -> (u64, bool) {
        // SAFETY: `object` is a copy this scavenge made or a remembered old object, so it starts with a header.
        let header = unsafe { space::read(object) };
        let end = object + (HEADER_WORDS + header_slots(header)) as u64 * 8;
        let mut young = false;
        let first = if header & WEAK != 0 { 1 } else { 0 };
        let mut slot = object + (HEADER_WORDS as u64 + first) * 8;
        let values = object + (HEADER_WORDS as u64 + value_slots(header) as u64) * 8;
        while slot < values {
            // SAFETY: `slot` is inside the object, and slots always hold the bits of a `W`.
            let value = self.forward(W::from_bits(unsafe { space::read(slot) }));
            // SAFETY: as above; `forward` moved other objects, never the one being scanned.
            unsafe { space::write(slot, value.bits()) };
            young |= value.addr().is_some_and(|addr| self.to.contains(addr));
            slot += 8;
        }
        (end, young)
    }

    /// Scans an already-remembered old object (counting its slots toward `remembered_slots_scanned`).
    fn scan_remembered(&mut self, object: u64) -> bool {
        // SAFETY: `object` is a live old-space object in `remembered`.
        let header = unsafe { space::read(object) };
        let first = if header & WEAK != 0 { 1 } else { 0 };
        self.remembered_slots_scanned += value_slots(header).saturating_sub(first) as u64;
        self.scan_old(object)
    }

    /// Scans an old object and sets its `REMEMBERED` bit to whether it still points into the nursery.
    pub(crate) fn scan_old(&mut self, object: u64) -> bool {
        let young = self.scan(object).1;
        // SAFETY: as in `scan`.
        unsafe {
            let header = space::read(object) & !REMEMBERED;
            space::write(object, if young { header | REMEMBERED } else { header });
        }
        young
    }
}
