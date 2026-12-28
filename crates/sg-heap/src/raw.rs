//! Access by value, for a caller that keeps values outside handles: an interpreter's registers.
//!
//! Any bits may be passed in. A pointer is followed only if an object starts at its address and the value's tag is
//! the one that object's kind gives, and every index is checked against the object. A stale value is therefore
//! refused, unless another object of the same sort has taken its address since.

use crate::{header_kind, header_slots, space, value_slots, Heap, Word, DATA, HEADER_WORDS};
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

impl<W: Word> Heap<W> {
    /// Makes `source` part of the roots from now on, in place of any before it.
    pub fn set_root_source(&self, source: Rc<dyn RootSource<W>>) {
        self.outside.replace(Some(source));
    }

    /// Whether `value` currently points into the active nursery semispace.
    #[inline]
    pub fn is_young(&self, value: W) -> bool {
        value.addr().is_some_and(|a| self.active.borrow().contains(a))
    }

    /// The address and header of the object `value` points at, if it points at one.
    pub(crate) fn object_at(&self, value: W) -> Option<(u64, u64)> {
        assert!(!self.collecting.get(), "the heap read during a collection");
        let addr = value.addr()?;
        let active = self.active.borrow();
        if !active.is_start(addr) && !self.old.borrow().is_start(addr) {
            return None;
        }
        // SAFETY: an object starts at `addr`, so its header is there.
        let header = unsafe { space::read(addr) };
        (W::pointer(header_kind(header), addr).bits() == value.bits()).then_some((addr, header))
    }

    /// The kind `object` was allocated with.
    pub fn kind_of(&self, object: W) -> Option<u16> {
        self.object_at(object).map(|(_, header)| header_kind(header))
    }

    /// How many slots, or words of a data object, `object` has.
    pub fn slots_of(&self, object: W) -> Option<u32> {
        self.object_at(object).map(|(_, header)| header_slots(header) as u32)
    }

    /// The value in a slot; a pointer read this way is stale after the next allocation.
    pub fn read_slot(&self, object: W, index: u32) -> Option<W> {
        let (addr, header) = self.object_at(object)?;
        ((index as usize) < value_slots(header)).then(|| self.load_raw(addr, index))
    }

    /// Stores a value in a slot; `false`, and nothing is stored, if either is not what it should be.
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

    pub fn shape_of(&self, object: W) -> Option<u64> {
        // SAFETY: the second word of an object is its shape word.
        self.object_at(object).map(|(addr, _)| unsafe { space::read(addr + 8) })
    }

    pub fn set_shape_of(&self, object: W, shape: u64) -> bool {
        let at = self.object_at(object);
        // SAFETY: as in `shape_of`.
        at.inspect(|&(addr, _)| unsafe { space::write(addr + 8, shape) }).is_some()
    }
}
