//! Access by value, for a caller that keeps values outside handles: an interpreter's registers.
//!
//! Any bits may be passed in. A pointer is followed only if an object starts at its address and the value's tag is
//! the one that object's kind gives, and every index is checked against the object. A stale value is therefore
//! refused, unless another object of the same sort has taken its address since.

use crate::{header, header_kind, header_slots, space, value_slots, Heap, Word, DATA, HEADER_WORDS, LARGE_BYTES, PROTO_HOLDER};
use std::cell::Cell;
use std::rc::Rc;

/// How many lendings to readers are under way, or [`TO_A_WRITER`]. While there is any, nothing moves and no data
/// changes, but for what the one writer does.
#[derive(Default)]
pub(crate) struct Loans(Cell<usize>);

const TO_A_WRITER: usize = usize::MAX;

impl Loans {
    /// Panics if anything is lent. `what` would move or change it.
    pub(crate) fn assert_none(&self, what: &str) {
        assert_eq!(self.0.get(), 0, "{what} while a part of the heap is lent (Heap::lend_units, lend_bytes)");
    }

    pub(crate) fn assert_no_writer(&self) {
        assert_ne!(self.0.get(), TO_A_WRITER, "bytes are lent to a writer (Heap::lend_bytes_mut)");
    }
}

/// One lending, until it is dropped: also when the borrower panics.
pub(crate) struct Lent<'a>(&'a Loans);

impl<'a> Lent<'a> {
    pub(crate) fn to_reader(loans: &'a Loans) -> Self {
        loans.assert_no_writer();
        loans.0.set(loans.0.get() + 1);
        Lent(loans)
    }

    pub(crate) fn to_writer(loans: &'a Loans) -> Self {
        loans.assert_none("lending to a writer");
        loans.0.set(TO_A_WRITER);
        Lent(loans)
    }
}

impl Drop for Lent<'_> {
    fn drop(&mut self) {
        let count = &self.0 .0;
        count.set(if count.get() == TO_A_WRITER { 0 } else { count.get() - 1 });
    }
}

/// Roots the heap does not own.
pub trait RootSource<W: Word> {
    /// Calls `visit` with every value that must be kept, and stores what it returns in that value's place: a
    /// collection moves objects. `visit` is all this may use of the heap or its scopes: allocating, collecting and
    /// reading panic. So does `visit` itself for a pointer at no object or one with the wrong tag, and that panic,
    /// inside the collector, ends the process.
    fn visit(&self, visit: &mut dyn FnMut(W) -> W);

    /// Visits every root that may point into the nursery during a minor scavenge, storing what `visit` returns back.
    /// `in_to(v)` returns true when `v` still resides in the nursery (to-space) after forwarding; once false, the
    /// root has been promoted to old space (or is non-pointer) and need not be visited again in future scavenges
    /// until overwritten. Default implementation visits all roots via [`Self::visit`].
    fn visit_young(&self, _in_to: &dyn Fn(W) -> bool, visit: &mut dyn FnMut(W) -> W) {
        self.visit(visit);
    }
}

/// Plan returned by a caller's shape resolver for [`Heap::read_object_prop`].
pub enum PropRead<M> {
    Inline(M, u32),
    Overflow(M, u32),
    AccessorInline(M, u32),
    AccessorOverflow(M, u32),
    Pair(M, u32, u32),
    None,
}

/// Outcome of [`Heap::read_object_prop`].
pub enum PropReadResult<M, W> {
    Dense(W),
    Prop(M, W, W),
}

/// Plan returned by a caller's shape resolver for [`Heap::write_object_prop`].
pub enum PropWrite {
    Inline(u32),
    Overflow(u32),
    None,
}

impl<W: Word> Heap<W> {
    /// Makes `source` part of the roots from now on, in place of any before it.
    pub fn set_root_source(&self, source: Rc<dyn RootSource<W>>) {
        self.outside.replace(Some(source));
    }

    /// Whether `value` currently points into the active nursery semispace.
    #[inline(always)]
    pub fn is_young(&self, value: W) -> bool {
        value.addr().is_some_and(|a| a >= self.active_start.get() && a < self.active_end.get())
    }

    /// The address and header of the object `value` points at, if it points at one.
    #[inline(always)]
    pub(crate) fn object_at(&self, value: W) -> Option<(u64, u64)> {
        assert!(!self.collecting.get(), "the heap read during a collection");
        let addr = value.addr()?;
        let slot = &self.starts_cache[crate::starts_cache_idx(addr)];
        if addr == 0 || slot.get() != addr {
            if !self.is_valid_start_slow(addr) {
                return None;
            }
            slot.set(addr);
        }
        // SAFETY: an object starts at `addr`, so its header is there.
        let header = unsafe { space::read(addr) };
        (W::pointer(header_kind(header), addr).bits() == value.bits()).then_some((addr, header))
    }

    #[cold]
    #[inline(never)]
    fn is_valid_start_slow(&self, addr: u64) -> bool {
        if addr >= self.active_start.get() && addr < self.active_end.get() {
            self.active.borrow().is_start(addr)
        } else {
            self.old.borrow().is_start(addr)
        }
    }

    /// The kind `object` was allocated with.
    #[inline]
    pub fn kind_of(&self, object: W) -> Option<u16> {
        self.object_at(object).map(|(_, header)| header_kind(header))
    }

    /// How many slots, or words of a data object, `object` has.
    #[inline]
    pub fn slots_of(&self, object: W) -> Option<u32> {
        self.object_at(object).map(|(_, header)| header_slots(header) as u32)
    }

    /// The value in a slot; a pointer read this way is stale after the next allocation.
    #[inline]
    pub fn read_slot(&self, object: W, index: u32) -> Option<W> {
        let (addr, header) = self.object_at(object)?;
        ((index as usize) < value_slots(header)).then(|| self.load_raw(addr, index))
    }

    /// Read two neighboring slots of the requested kind with one pointer check.
    /// As with read_slot, neither value is rooted across allocation.
    #[inline]
    pub fn read_pair(&self, object: W, kind: u16, first: u32) -> Option<(W, W)> {
        let (addr, header) = self.object_at(object)?;
        let second = first.checked_add(1)?;
        if header_kind(header) != kind || second as usize >= value_slots(header) {
            return None;
        }
        Some((self.load_raw(addr, first), self.load_raw(addr, second)))
    }

    /// Stores a value in a slot; `false`, and nothing is stored, if either is not what it should be.
    #[inline]
    pub fn write_slot(&self, object: W, index: u32, value: W) -> bool {
        let Some((addr, header)) = self.object_at(object) else { return false };
        if index as usize >= value_slots(header) || (value.addr().is_some() && self.object_at(value).is_none()) {
            return false;
        }
        self.store_raw(addr, index, value);
        true
    }

    /// The address of word `index` of the data object `object` points at.
    fn data_word(&self, object: W, index: u32) -> Option<u64> {
        let (addr, header) = self.object_at(object)?;
        let in_range = header & DATA != 0 && (index as usize) < header_slots(header);
        in_range.then(|| addr + (HEADER_WORDS as u64 + u64::from(index)) * 8)
    }

    pub fn read_data(&self, object: W, index: u32) -> Option<u64> {
        // SAFETY: `data_word` checked that the word is inside a data object.
        self.data_word(object, index).map(|at| unsafe { space::read(at) })
    }

    pub fn write_data(&self, object: W, index: u32, word: u64) -> bool {
        self.lent.assert_none("a write");
        let at = self.data_word(object, index);
        // SAFETY: `data_word` checked that the word is inside a data object.
        at.inspect(|&at| unsafe { space::write(at, word) }).is_some()
    }

    /// Lends `f` the data object `object` points at as 16-bit units, without a copy: `units` of them from the start
    /// of word `first`, the unit in a word's lowest bits first. `None`, and `f` is not run, if `object` is not a
    /// data object or the units do not fit in it.
    ///
    /// While `f` runs, allocating, collecting and writing a data word panic. Reading does not.
    pub fn lend_units<R>(&self, object: W, first: u32, units: u32, f: impl FnOnce(&[u16]) -> R) -> Option<R> {
        const { assert!(cfg!(target_endian = "little"), "a word's lowest bits are its first unit") };
        let (addr, header) = self.object_at(object)?;
        let words = u64::from(first) + u64::from(units).div_ceil(4);
        if header & DATA == 0 || words > header_slots(header) as u64 {
            return None;
        }
        let at = addr + (HEADER_WORDS as u64 + u64::from(first)) * 8;
        // SAFETY: the units are inside the object, whose words are all initialised, and a word's address is aligned
        // for a `u16`. The slice lives until `f` returns, and until then nothing writes these words: the object
        // cannot be freed, moved or poisoned (`alloc_raw`, `collect` and `scavenge` panic) and its data cannot be
        // stored to (`write_data` panics). A data object has no other writer.
        let slice =
            unsafe { std::slice::from_raw_parts(std::ptr::with_exposed_provenance(at as usize), units as usize) };
        let _lent = Lent::to_reader(&self.lent);
        Some(f(slice))
    }

    /// Copies `units` directly into a data object starting at `first_word` plus `unit_offset` 16-bit units.
    pub fn write_units(&self, object: W, first_word: u32, unit_offset: usize, units: &[u16]) -> bool {
        const { assert!(cfg!(target_endian = "little"), "a word's lowest bits are its first unit") };
        self.lent.assert_none("a write");
        let Some((addr, header)) = self.object_at(object) else { return false };
        let Some(end_units) = unit_offset.checked_add(units.len()) else { return false };
        let words = u64::from(first_word) + (end_units as u64).div_ceil(4);
        if header & DATA == 0 || words > header_slots(header) as u64 {
            return false;
        }
        let at = addr + (HEADER_WORDS as u64 + u64::from(first_word)) * 8 + (unit_offset as u64) * 2;
        // SAFETY: `words <= header_slots(header)` guarantees `[at, at + units.len() * 2)` lies inside this
        // initialized data object, is 2-byte aligned, has no active loans (`assert_none`), and cannot overlap `units`.
        unsafe {
            std::ptr::copy_nonoverlapping(
                units.as_ptr(),
                std::ptr::with_exposed_provenance_mut::<u16>(at as usize),
                units.len(),
            );
        }
        true
    }

    /// Copies `units` 16-bit units directly from `src` into `dst` without allocating an intermediate buffer.
    pub fn copy_units(
        &self,
        dst: W,
        dst_first: u32,
        dst_unit_offset: usize,
        src: W,
        src_first: u32,
        units: u32,
    ) -> bool {
        const { assert!(cfg!(target_endian = "little"), "a word's lowest bits are its first unit") };
        self.lent.assert_none("a write");
        let Some((dst_addr, dst_header)) = self.object_at(dst) else { return false };
        let Some((src_addr, src_header)) = self.object_at(src) else { return false };
        let Some(dst_end) = dst_unit_offset.checked_add(units as usize) else { return false };
        let dst_words = u64::from(dst_first) + (dst_end as u64).div_ceil(4);
        let src_words = u64::from(src_first) + u64::from(units).div_ceil(4);
        if dst_header & DATA == 0
            || src_header & DATA == 0
            || dst_words > header_slots(dst_header) as u64
            || src_words > header_slots(src_header) as u64
        {
            return false;
        }
        let dst_at = dst_addr + (HEADER_WORDS as u64 + u64::from(dst_first)) * 8 + (dst_unit_offset as u64) * 2;
        let src_at = src_addr + (HEADER_WORDS as u64 + u64::from(src_first)) * 8;
        // SAFETY: both ranges were bounds-checked against their respective data objects, are 2-byte aligned,
        // and no loans exist. `ptr::copy` handles aliasing cleanly if `dst == src`.
        unsafe {
            std::ptr::copy(
                std::ptr::with_exposed_provenance::<u16>(src_at as usize),
                std::ptr::with_exposed_provenance_mut::<u16>(dst_at as usize),
                units as usize,
            );
        }
        true
    }

    /// Fast-path nursery allocation + concatenation of two UTF-16 `DATA` strings without opening a `Scope`.
    /// Returns `None` if nursery is full, too large, or GC is due so the caller falls back to `Scope::alloc_data`.
    #[inline]
    pub fn concat_nursery_units_fast(&self, kind: u16, a: W, len_a: u32, b: W, len_b: u32) -> Option<W> {
        if self.collecting.get()
            || self.config.stress != 0
            || self.old.borrow().used_bytes() > self.collect_at.get()
        {
            return None;
        }
        self.lent.assert_none("allocation");
        let total = len_a.checked_add(len_b)?;
        let slots = 1u32.checked_add(total.div_ceil(4))?;
        let words = HEADER_WORDS + slots as usize;
        if words * 8 > LARGE_BYTES {
            return None;
        }
        let (a_addr, a_header) = self.object_at(a)?;
        let (b_addr, b_header) = self.object_at(b)?;
        if a_header & DATA == 0
            || b_header & DATA == 0
            || 1 + len_a.div_ceil(4) as usize > header_slots(a_header)
            || 1 + len_b.div_ceil(4) as usize > header_slots(b_header)
        {
            return None;
        }
        let addr = self.active.borrow_mut().bump(words)?;
        let mut counters = self.counters.get();
        counters.allocations += 1;
        counters.allocated_bytes += words as u64 * 8;
        self.counters.set(counters);
        let dst_units = addr + (HEADER_WORDS as u64 + 1) * 8;
        let a_units = a_addr + (HEADER_WORDS as u64 + 1) * 8;
        let b_units = b_addr + (HEADER_WORDS as u64 + 1) * 8;
        // SAFETY: `bump` returned `words` unused words inside the active nursery without moving `a` or `b`,
        // both source lengths were checked against their headers, and all pointers are 2-byte aligned and non-overlapping.
        unsafe {
            space::write(addr, header(kind, slots) | DATA);
            space::write(addr + 8, 0);
            space::write(addr + HEADER_WORDS as u64 * 8, u64::from(total));
            if total % 4 != 0 {
                space::write(addr + (words as u64 - 1) * 8, 0);
            }
            if len_a > 0 {
                std::ptr::copy_nonoverlapping(
                    std::ptr::with_exposed_provenance::<u16>(a_units as usize),
                    std::ptr::with_exposed_provenance_mut::<u16>(dst_units as usize),
                    len_a as usize,
                );
            }
            if len_b > 0 {
                std::ptr::copy_nonoverlapping(
                    std::ptr::with_exposed_provenance::<u16>(b_units as usize),
                    std::ptr::with_exposed_provenance_mut::<u16>((dst_units + u64::from(len_a) * 2) as usize),
                    len_b as usize,
                );
            }
        }
        self.record_start(addr);
        Some(W::pointer(kind, addr))
    }

    #[inline]
    pub fn shape_of(&self, object: W) -> Option<u64> {
        // SAFETY: the second word of an object is its shape word.
        self.object_at(object).map(|(addr, _)| unsafe { space::read(addr + 8) })
    }

    pub fn set_shape_of(&self, object: W, shape: u64) -> bool {
        let at = self.object_at(object);
        // SAFETY: as in `shape_of`.
        at.inspect(|&(addr, _)| unsafe { space::write(addr + 8, shape) }).is_some()
    }

    /// Marks `object` as a prototype holder (header bit 15, preserved across scavenges).
    #[inline]
    pub fn mark_proto_holder(&self, object: W) -> bool {
        let Some((addr, header)) = self.object_at(object) else { return false };
        if header & PROTO_HOLDER == 0 {
            // SAFETY: `addr` is a live object start; bit 15 (`PROTO_HOLDER`) does not overlap GC/kind/slot bits.
            unsafe { space::write(addr, header | PROTO_HOLDER) };
        }
        true
    }

    /// Returns whether `object` is a live object marked with `PROTO_HOLDER`.
    #[inline]
    pub fn is_proto_holder(&self, object: W) -> bool {
        self.object_at(object).is_some_and(|(_, header)| header & PROTO_HOLDER != 0)
    }

    /// Reads slot `slot` of `object` if `object` is a live object whose low 32-bit shape word equals `expected_shape`.
    #[inline]
    pub fn read_slot_if_shape(&self, object: W, expected_shape: u32, slot: u32) -> Option<W> {
        let (addr, header) = self.object_at(object)?;
        if self.shape_raw(addr) as u32 != expected_shape || (slot as usize) >= value_slots(header) {
            return None;
        }
        Some(self.load_raw(addr, slot))
    }

    /// Reads `index` from the overflow array in `overflow_slot` of `object` if its shape matches `expected_shape`.
    #[inline]
    pub fn read_overflow_if_shape(&self, object: W, expected_shape: u32, overflow_slot: u32, index: u32) -> Option<W> {
        let (addr, header) = self.object_at(object)?;
        if self.shape_raw(addr) as u32 != expected_shape || (overflow_slot as usize) >= value_slots(header) {
            return None;
        }
        let overflow = self.load_raw(addr, overflow_slot);
        let ov_addr = overflow.addr()?;
        let ov_header = self.header_of(ov_addr);
        if (index as usize) >= value_slots(ov_header) {
            return None;
        }
        Some(self.load_raw(ov_addr, index))
    }

    /// Walks `hops` (`0..=15`) prototype links from `object` after checking `expected_shape` on `object`
    /// and (when `hops >= 1`) `p1_shape` on `object[proto_slot]` (deeper prototype-chain integrity is guarded
    /// by `ProtoId` in `p1_shape` + `shape_epoch`), then reads `slot` (inline or overflow). When `pair_slot`
    /// is `Some(idx)` (`0` = getter, `1` = setter), dereferences the accessor pair and returns slot `idx`.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn read_proto_if_shape(
        &self,
        object: W,
        expected_shape: u32,
        proto_slot: u32,
        p1_shape: u32,
        hops: u8,
        slot: u32,
        overflow_slot: Option<u32>,
        pair_slot: Option<u32>,
    ) -> Option<W> {
        let (mut addr, mut header) = self.object_at(object)?;
        if self.shape_raw(addr) as u32 != expected_shape {
            return None;
        }
        if hops >= 1 {
            if (proto_slot as usize) >= value_slots(header) {
                return None;
            }
            let p1 = self.load_raw(addr, proto_slot);
            addr = p1.addr()?;
            if self.shape_raw(addr) as u32 != p1_shape {
                return None;
            }
            header = self.header_of(addr);
            for _ in 1..hops {
                if (proto_slot as usize) >= value_slots(header) {
                    return None;
                }
                let next = self.load_raw(addr, proto_slot);
                addr = next.addr()?;
                header = self.header_of(addr);
            }
        }
        let held = match overflow_slot {
            None => ((slot as usize) < value_slots(header)).then(|| self.load_raw(addr, slot))?,
            Some(ov_slot) => {
                if (ov_slot as usize) >= value_slots(header) {
                    return None;
                }
                let ov = self.load_raw(addr, ov_slot);
                let ov_addr = ov.addr()?;
                let ov_header = self.header_of(ov_addr);
                ((slot as usize) < value_slots(ov_header)).then(|| self.load_raw(ov_addr, slot))?
            }
        };
        let Some(p_slot) = pair_slot else {
            return Some(held);
        };
        let pair_addr = held.addr()?;
        ((p_slot as usize) < value_slots(self.header_of(pair_addr))).then(|| self.load_raw(pair_addr, p_slot))
    }

    /// Returns `true` when `object` matches `expected_shape` and its `proto_slot` points to a heap object
    /// matching `p1_shape` (used by `IC_PROTO_MISSING` to return `undefined` without walking prototypes).
    #[inline]
    pub fn check_proto_missing_if_shape(
        &self,
        object: W,
        expected_shape: u32,
        proto_slot: u32,
        p1_shape: u32,
    ) -> bool {
        if p1_shape == 0 {
            return false;
        }
        let Some((addr, header)) = self.object_at(object) else { return false };
        if self.shape_raw(addr) as u32 != expected_shape || (proto_slot as usize) >= value_slots(header) {
            return false;
        }
        let p1 = self.load_raw(addr, proto_slot);
        let Some(p1_addr) = p1.addr() else { return false };
        self.shape_raw(p1_addr) as u32 == p1_shape
    }

    /// Writes `value` into `slot` of `object` if its shape matches `expected_shape`.
    #[inline]
    pub fn write_slot_if_shape(&self, object: W, expected_shape: u32, slot: u32, value: W) -> bool {
        let Some((addr, header)) = self.object_at(object) else { return false };
        if self.shape_raw(addr) as u32 != expected_shape || (slot as usize) >= value_slots(header) {
            return false;
        }
        if value.addr().is_some() && self.object_at(value).is_none() {
            return false;
        }
        self.store_raw(addr, slot, value);
        true
    }

    /// Writes `value` into `index` of `object`'s overflow array if its shape matches `expected_shape`.
    #[inline]
    pub fn write_overflow_if_shape(&self, object: W, expected_shape: u32, overflow_slot: u32, index: u32, value: W) -> bool {
        let Some((addr, header)) = self.object_at(object) else { return false };
        if self.shape_raw(addr) as u32 != expected_shape || (overflow_slot as usize) >= value_slots(header) {
            return false;
        }
        let overflow = self.load_raw(addr, overflow_slot);
        let Some(ov_addr) = overflow.addr() else { return false };
        let ov_header = self.header_of(ov_addr);
        if (index as usize) >= value_slots(ov_header) {
            return false;
        }
        if value.addr().is_some() && self.object_at(value).is_none() {
            return false;
        }
        self.store_raw(ov_addr, index, value);
        true
    }

    /// Transitions a non-prototype `object` from `from_shape` to `to_shape` and stores `value` into inline `slot`.
    /// When `check_proto` is true (`SetProp`), verifies `object[proto_slot]` matches `p1_shape` (`0` = non-object/null).
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn transition_inline_if_shape(
        &self,
        object: W,
        from_shape: u32,
        proto_slot: u32,
        p1_shape: u32,
        to_shape: u32,
        slot: u32,
        value: W,
        check_proto: bool,
    ) -> bool {
        let Some((addr, header)) = self.object_at(object) else { return false };
        let shape_word = self.shape_raw(addr);
        let obj_slots = value_slots(header);
        if header & PROTO_HOLDER != 0
            || shape_word as u32 != from_shape
            || (slot as usize) >= obj_slots
            || (check_proto && (proto_slot as usize) >= obj_slots)
        {
            return false;
        }
        if check_proto {
            let p1 = self.load_raw(addr, proto_slot);
            if p1_shape == 0 {
                if p1.addr().is_some() {
                    return false;
                }
            } else {
                let Some(p1_addr) = p1.addr() else { return false };
                if self.shape_raw(p1_addr) as u32 != p1_shape {
                    return false;
                }
            }
        }
        if value.addr().is_some() && self.object_at(value).is_none() {
            return false;
        }
        let new_word = (shape_word & !u64::from(u32::MAX)) | u64::from(to_shape);
        self.set_shape_raw(addr, new_word);
        self.store_raw(addr, slot, value);
        true
    }

    /// Transitions a non-prototype `object` from `from_shape` to `to_shape` and stores `value` into overflow `slot`
    /// when an overflow array already exists with capacity > `slot`. When `check_proto` is true, verifies `p1_shape`.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn transition_overflow_if_shape(
        &self,
        object: W,
        from_shape: u32,
        overflow_slot: u32,
        proto_slot: u32,
        p1_shape: u32,
        to_shape: u32,
        slot: u32,
        value: W,
        check_proto: bool,
    ) -> bool {
        let Some((addr, header)) = self.object_at(object) else { return false };
        let shape_word = self.shape_raw(addr);
        let obj_slots = value_slots(header);
        if header & PROTO_HOLDER != 0
            || shape_word as u32 != from_shape
            || (overflow_slot as usize) >= obj_slots
            || (check_proto && (proto_slot as usize) >= obj_slots)
        {
            return false;
        }
        if check_proto {
            let p1 = self.load_raw(addr, proto_slot);
            if p1_shape == 0 {
                if p1.addr().is_some() {
                    return false;
                }
            } else {
                let Some(p1_addr) = p1.addr() else { return false };
                if self.shape_raw(p1_addr) as u32 != p1_shape {
                    return false;
                }
            }
        }
        let ov = self.load_raw(addr, overflow_slot);
        let Some(ov_addr) = ov.addr() else { return false };
        if (slot as usize) >= value_slots(self.header_of(ov_addr)) {
            return false;
        }
        if value.addr().is_some() && self.object_at(value).is_none() {
            return false;
        }
        let new_word = (shape_word & !u64::from(u32::MAX)) | u64::from(to_shape);
        self.set_shape_raw(addr, new_word);
        self.store_raw(ov_addr, slot, value);
        true
    }

    /// Reads an own dense element or shape-resolved property from `object` with a single `object_at` check
    /// and zero `Scope` allocation.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn read_object_prop<M>(
        &self,
        object: W,
        overflow_slot: u32,
        elements_slot: u32,
        dense_index: Option<u32>,
        hole: W,
        len_of: impl FnOnce(W) -> Option<u32>,
        resolve: impl FnOnce(u64) -> PropRead<M>,
    ) -> Option<PropReadResult<M, W>> {
        let (addr, header) = self.object_at(object)?;
        let slots = value_slots(header);
        if let Some(index) = dense_index {
            if (elements_slot as usize) < slots {
                if let Some(elems_addr) = self.load_raw(addr, elements_slot).addr() {
                    let elems_slots = value_slots(self.header_of(elems_addr));
                    if elems_slots >= 2 {
                        if let Some(len) = len_of(self.load_raw(elems_addr, 0)) {
                            if index < len {
                                let eslot = 2usize.checked_add(index as usize)?;
                                if eslot < elems_slots {
                                    let v = self.load_raw(elems_addr, eslot as u32);
                                    if v.bits() != hole.bits() {
                                        return Some(PropReadResult::Dense(v));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let shape_word = self.shape_raw(addr);
        let plan = {
            let _lent = Lent::to_reader(&self.lent);
            resolve(shape_word)
        };
        let read_pair_pair = |held: W| -> Option<(W, W)> {
            let paddr = held.addr()?;
            if value_slots(self.header_of(paddr)) < 2 {
                return None;
            }
            Some((self.load_raw(paddr, 0), self.load_raw(paddr, 1)))
        };
        match plan {
            PropRead::Inline(m, s) if (s as usize) < slots => {
                Some(PropReadResult::Prop(m, self.load_raw(addr, s), W::EMPTY))
            }
            PropRead::Overflow(m, s) if (overflow_slot as usize) < slots => {
                let ov_addr = self.load_raw(addr, overflow_slot).addr()?;
                ((s as usize) < value_slots(self.header_of(ov_addr)))
                    .then(|| PropReadResult::Prop(m, self.load_raw(ov_addr, s), W::EMPTY))
            }
            PropRead::AccessorInline(m, s) if (s as usize) < slots => {
                let (g, set) = read_pair_pair(self.load_raw(addr, s))?;
                Some(PropReadResult::Prop(m, g, set))
            }
            PropRead::AccessorOverflow(m, s) if (overflow_slot as usize) < slots => {
                let ov_addr = self.load_raw(addr, overflow_slot).addr()?;
                if (s as usize) >= value_slots(self.header_of(ov_addr)) {
                    return None;
                }
                let (g, set) = read_pair_pair(self.load_raw(ov_addr, s))?;
                Some(PropReadResult::Prop(m, g, set))
            }
            PropRead::Pair(m, a, b) if (a as usize) < slots && (b as usize) < slots => {
                Some(PropReadResult::Prop(m, self.load_raw(addr, a), self.load_raw(addr, b)))
            }
            _ => None,
        }
    }

    /// Writes an existing own dense element or shape-resolved data property on `object` with a single
    /// `object_at(object)` check and zero `Scope` allocation.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn write_object_prop(
        &self,
        object: W,
        overflow_slot: u32,
        elements_slot: u32,
        dense_index: Option<u32>,
        hole: W,
        value: W,
        len_of: impl FnOnce(W) -> Option<u32>,
        resolve: impl FnOnce(u64) -> PropWrite,
    ) -> bool {
        let Some((addr, header)) = self.object_at(object) else { return false };
        if value.addr().is_some() && self.object_at(value).is_none() {
            return false;
        }
        let slots = value_slots(header);
        if let Some(index) = dense_index {
            if (elements_slot as usize) < slots {
                if let Some(elems_addr) = self.load_raw(addr, elements_slot).addr() {
                    let elems_slots = value_slots(self.header_of(elems_addr));
                    if elems_slots >= 2 {
                        if let Some(len) = len_of(self.load_raw(elems_addr, 0)) {
                            if index < len {
                                if let Some(eslot) = 2usize.checked_add(index as usize) {
                                    if eslot < elems_slots && self.load_raw(elems_addr, eslot as u32).bits() != hole.bits()
                                    {
                                        self.store_raw(elems_addr, eslot as u32, value);
                                        return true;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let shape_word = self.shape_raw(addr);
        let plan = {
            let _lent = Lent::to_reader(&self.lent);
            resolve(shape_word)
        };
        match plan {
            PropWrite::Inline(s) if (s as usize) < slots => {
                self.store_raw(addr, s, value);
                true
            }
            PropWrite::Overflow(s) if (overflow_slot as usize) < slots => {
                let Some(ov_addr) = self.load_raw(addr, overflow_slot).addr() else { return false };
                if (s as usize) >= value_slots(self.header_of(ov_addr)) {
                    return false;
                }
                self.store_raw(ov_addr, s, value);
                true
            }
            _ => false,
        }
    }

    /// Reads dense element `index` from `object`'s elements array at `elements_slot` if `allow_shape(shape_word)` holds
    /// and the stored value is not `hole`.
    #[inline]
    pub fn read_dense_element(
        &self,
        object: W,
        expected_kind: u16,
        elements_slot: u32,
        index: u32,
        hole: W,
        len_of: impl FnOnce(W) -> Option<u32>,
        allow_shape: impl FnOnce(u64) -> bool,
    ) -> Option<W> {
        let (addr, header) = self.object_at(object)?;
        if header_kind(header) != expected_kind || (elements_slot as usize) >= value_slots(header) {
            return None;
        }
        if !allow_shape(self.shape_raw(addr)) {
            return None;
        }
        let elems = self.load_raw(addr, elements_slot);
        let elems_addr = elems.addr()?;
        let elems_header = self.header_of(elems_addr);
        let elems_slots = value_slots(elems_header);
        if elems_slots < 2 {
            return None;
        }
        let len = len_of(self.load_raw(elems_addr, 0))?;
        let slot = 2usize.checked_add(index as usize)?;
        if index >= len || slot >= elems_slots {
            return None;
        }
        let v = self.load_raw(elems_addr, slot as u32);
        (v.bits() != hole.bits()).then_some(v)
    }

    /// Overwrites an existing non-hole dense element `index` in `object`'s elements array.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn write_dense_element(
        &self,
        object: W,
        expected_kind: u16,
        elements_slot: u32,
        index: u32,
        value: W,
        hole: W,
        len_of: impl FnOnce(W) -> Option<u32>,
        allow_shape: impl FnOnce(u64) -> bool,
    ) -> bool {
        let Some((addr, header)) = self.object_at(object) else { return false };
        if header_kind(header) != expected_kind || (elements_slot as usize) >= value_slots(header) {
            return false;
        }
        if !allow_shape(self.shape_raw(addr)) {
            return false;
        }
        let elems = self.load_raw(addr, elements_slot);
        let Some(elems_addr) = elems.addr() else { return false };
        let elems_header = self.header_of(elems_addr);
        let elems_slots = value_slots(elems_header);
        if elems_slots < 2 {
            return false;
        }
        let Some(len) = len_of(self.load_raw(elems_addr, 0)) else { return false };
        let Some(slot) = 2usize.checked_add(index as usize) else { return false };
        if index >= len || slot >= elems_slots {
            return false;
        }
        if self.load_raw(elems_addr, slot as u32).bits() == hole.bits() {
            return false;
        }
        if value.addr().is_some() && self.object_at(value).is_none() {
            return false;
        }
        self.store_raw(elems_addr, slot as u32, value);
        true
    }

    /// Lends `f` the dense elements slice `[0..len]` of `object` without allocating.
    #[inline]
    pub fn lend_dense_elements<R>(
        &self,
        object: W,
        expected_kind: u16,
        elements_slot: u32,
        len_of: impl FnOnce(W) -> Option<u32>,
        allow_shape: impl FnOnce(u64) -> bool,
        f: impl FnOnce(&[W]) -> R,
    ) -> Option<R> {
        let (addr, header) = self.object_at(object)?;
        if header_kind(header) != expected_kind || (elements_slot as usize) >= value_slots(header) {
            return None;
        }
        if !allow_shape(self.shape_raw(addr)) {
            return None;
        }
        let elems = self.load_raw(addr, elements_slot);
        let Some(elems_addr) = elems.addr() else {
            return Some(f(&[]));
        };
        let elems_header = self.header_of(elems_addr);
        let elems_slots = value_slots(elems_header);
        if elems_slots < 2 {
            return Some(f(&[]));
        }
        let len = len_of(self.load_raw(elems_addr, 0))? as usize;
        if 2 + len > elems_slots {
            return None;
        }
        let at = elems_addr + (HEADER_WORDS as u64 + 2) * 8;
        // SAFETY: `2 + len <= elems_slots`, every slot holds a valid `W` (`size_of::<W>() == 8`, 8-byte aligned),
        // and `Lent::to_reader` prevents any allocation, collection, or mutation while `f` runs.
        const { assert!(std::mem::size_of::<W>() == 8 && std::mem::align_of::<W>() <= 8) };
        let slice = unsafe { std::slice::from_raw_parts(std::ptr::with_exposed_provenance::<W>(at as usize), len) };
        let _lent = Lent::to_reader(&self.lent);
        Some(f(slice))
    }

    /// Walks an environment chain `depth` hops from `env` (either an `env_kind` object or a script function whose
    /// environment sits in `fn_env_slot`) and reads `slot + 1`.
    #[inline]
    pub fn env_get_fast(&self, env: W, env_kind: u16, obj_kind: u16, fn_env_slot: u32, depth: u8, slot: u32) -> Option<W> {
        let (mut addr, mut header) = self.object_at(env)?;
        if header_kind(header) == obj_kind {
            if (fn_env_slot as usize) >= value_slots(header) {
                return None;
            }
            let e = self.load_raw(addr, fn_env_slot);
            addr = e.addr()?;
            header = self.header_of(addr);
        }
        if header_kind(header) != env_kind {
            return None;
        }
        for _ in 0..depth {
            let outer = self.load_raw(addr, 0);
            addr = outer.addr()?;
            header = self.header_of(addr);
            if header_kind(header) != env_kind {
                return None;
            }
        }
        let idx = slot.checked_add(1)?;
        ((idx as usize) < value_slots(header)).then(|| self.load_raw(addr, idx))
    }

    /// Walks an environment chain `depth` hops and writes `value` to `slot + 1` with the write barrier.
    #[inline]
    pub fn env_set_fast(
        &self,
        env: W,
        env_kind: u16,
        obj_kind: u16,
        fn_env_slot: u32,
        depth: u8,
        slot: u32,
        value: W,
    ) -> bool {
        let Some((mut addr, mut header)) = self.object_at(env) else { return false };
        if header_kind(header) == obj_kind {
            if (fn_env_slot as usize) >= value_slots(header) {
                return false;
            }
            let e = self.load_raw(addr, fn_env_slot);
            let Some(next) = e.addr() else { return false };
            addr = next;
            header = self.header_of(addr);
        }
        if header_kind(header) != env_kind {
            return false;
        }
        for _ in 0..depth {
            let outer = self.load_raw(addr, 0);
            let Some(next) = outer.addr() else { return false };
            addr = next;
            header = self.header_of(addr);
            if header_kind(header) != env_kind {
                return false;
            }
        }
        let Some(idx) = slot.checked_add(1) else { return false };
        if (idx as usize) >= value_slots(header) {
            return false;
        }
        if value.addr().is_some() && self.object_at(value).is_none() {
            return false;
        }
        self.store_raw(addr, idx, value);
        true
    }

    /// Appends `value` directly at `index == elems_len` inside an existing dense elements backing array
    /// when it already has spare capacity (`2 + index < elems_slots`), updating `elems_len` and `present`
    /// with the generational write barrier and zero heap allocation.
    #[inline]
    pub fn append_dense_element(
        &self,
        object: W,
        elements_slot: u32,
        index: u32,
        value: W,
        len_of: impl FnOnce(W) -> Option<u32>,
        present_of: impl FnOnce(W) -> Option<u32>,
        make_int32: impl Fn(i32) -> W,
    ) -> bool {
        let Some((addr, header)) = self.object_at(object) else { return false };
        if (elements_slot as usize) >= value_slots(header) {
            return false;
        }
        let elems = self.load_raw(addr, elements_slot);
        let Some((elems_addr, elems_header)) = self.object_at(elems) else { return false };
        let Some(slot) = index.checked_add(2) else { return false };
        if (slot as usize) >= value_slots(elems_header) {
            return false;
        }
        if len_of(self.load_raw(elems_addr, 0)) != Some(index) {
            return false;
        }
        let Some(present) = present_of(self.load_raw(elems_addr, 1)) else { return false };
        if value.addr().is_some() && self.object_at(value).is_none() {
            return false;
        }
        self.store_raw(elems_addr, slot, value);
        self.store_raw(elems_addr, 0, make_int32((index + 1) as i32));
        self.store_raw(elems_addr, 1, make_int32((present + 1) as i32));
        true
    }

    /// Pops the last own dense element at `index` (`elem_len == index + 1`) when it is not a hole,
    /// clearing its slot to `hole` and decrementing both length and present counts.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn pop_dense_element(
        &self,
        object: W,
        elements_slot: u32,
        index: u32,
        hole: W,
        len_of: impl FnOnce(W) -> Option<u32>,
        present_of: impl FnOnce(W) -> Option<u32>,
        make_int32: impl Fn(i32) -> W,
    ) -> Option<W> {
        let (addr, header) = self.object_at(object)?;
        if (elements_slot as usize) >= value_slots(header) {
            return None;
        }
        let elems = self.load_raw(addr, elements_slot);
        let (elems_addr, elems_header) = self.object_at(elems)?;
        let slot = index.checked_add(2)?;
        if (slot as usize) >= value_slots(elems_header) {
            return None;
        }
        if len_of(self.load_raw(elems_addr, 0)) != Some(index + 1) {
            return None;
        }
        let present = present_of(self.load_raw(elems_addr, 1))?;
        if present == 0 {
            return None;
        }
        let val = self.load_raw(elems_addr, slot);
        if val.bits() == hole.bits() {
            return None;
        }
        self.store_raw(elems_addr, slot, hole);
        self.store_raw(elems_addr, 0, make_int32(index as i32));
        self.store_raw(elems_addr, 1, make_int32((present - 1) as i32));
        Some(val)
    }

    /// Executes the generational write barrier for a slot write already performed by JIT code into `object`.
    #[inline]
    pub fn write_barrier_after_jit_store(&self, object: W, slot: u32, value: W) {
        if let Some((addr, _)) = self.object_at(object) {
            self.store_raw(addr, slot, value);
        }
    }
}
