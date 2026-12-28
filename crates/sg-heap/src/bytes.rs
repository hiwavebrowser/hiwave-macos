//! Bytes objects: what an `ArrayBuffer` and the views of it read and write.
//!
//! A bytes object starts with four words of the heap's own, which no other method reads or writes: how long it is,
//! how long it may get with two flags beside that, how many bytes are really there (its room), and where they are.
//! Up to [`INLINE`] bytes that never grow follow these words, and move with the object. Any others lie in a [`Block`]
//! that belongs to the object: the object is then old from birth, so it stays where it is, and the sweep that finds
//! it dead frees the block. Its bytes count as the old space's.
//!
//! What the maximums of all objects come to has a limit of its own, `Config::max_all_maximums`: each is counted until
//! its object is detached or swept.
//!
//! Every access is checked against the length here, whatever length the caller goes by. The length is never more than
//! the room, and the bytes between the two are zero.

use crate::raw::Lent;
use crate::{space, Heap, Local, OutOfMemory, Scope, Word, BORROWED, BYTES, HEADER_WORDS, LARGE_BYTES, MARKED};
use std::alloc::{alloc_zeroed, dealloc, realloc, Layout};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::mem::ManuallyDrop;
use std::ptr::NonNull;
use std::rc::Rc;

const LENGTH: u64 = 0;
const MAXIMUM: u64 = 1;
const ROOM: u64 = 2;
/// The address of the block, or 0 when the bytes follow these words.
const PLACE: u64 = 3;
const OWN_WORDS: usize = 4;

/// Flags beside the maximum, which is below them.
const DETACHED: u64 = 1 << 63;
const RESIZABLE: u64 = 1 << 62;
const FLAGS: u64 = DETACHED | RESIZABLE;

/// The most bytes kept in the object itself: it is then no larger than the nursery takes.
const INLINE: u64 = (LARGE_BYTES - (HEADER_WORDS + OWN_WORDS) * 8) as u64;

/// What a bytes object says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BytesInfo {
    pub length: u64,
    /// The longest it can be made, when it was made to change its length.
    pub maximum: Option<u64>,
    /// Its bytes were taken away or given to another; its length is 0 for good.
    pub detached: bool,
}

/// A proven-valid borrowed external byte span and its liveness gate.
///
/// Constructed via [`BorrowedSpan::new`] (`unsafe fn`) where the caller proves the backing memory remains valid,
/// initialized, and unaliased during transient reads/writes while the returned [`BorrowedGuard`] is live.
pub struct BorrowedSpan {
    ptr: *mut u8,
    len: usize,
    live: Rc<Cell<bool>>,
}

/// RAII liveness guard for a [`BorrowedSpan`]. Dropping it or calling [`BorrowedGuard::detach`] immediately marks
/// any JS `ArrayBuffer` viewing this span detached so no future access can read or write the backing memory.
pub struct BorrowedGuard {
    live: Rc<Cell<bool>>,
}

impl BorrowedGuard {
    /// Immediately marks the borrowed span detached.
    pub fn detach(&self) {
        self.live.set(false);
    }

    /// Whether the borrowed span is still live.
    pub fn is_live(&self) -> bool {
        self.live.get()
    }
}

impl Drop for BorrowedGuard {
    fn drop(&mut self) {
        self.live.set(false);
    }
}

impl BorrowedSpan {
    /// Creates a borrowed external byte span and its RAII [`BorrowedGuard`].
    ///
    /// # Safety
    /// While the returned [`BorrowedGuard`] has not been dropped or detached:
    /// - If `len > 0`, `ptr` must point to `len` valid, initialized, writable bytes belonging to a single allocation
    ///   that outlives the guard and is never reallocated or freed while the guard is live.
    /// - No Rust `&[u8]` or `&mut [u8]` reference to that memory may coexist with any heap read or write on the
    ///   bytes object viewing this span.
    pub unsafe fn new(ptr: *mut u8, len: usize) -> (Self, BorrowedGuard) {
        let ptr = if len == 0 { NonNull::<u8>::dangling().as_ptr() } else { ptr };
        let live = Rc::new(Cell::new(true));
        (BorrowedSpan { ptr, len, live: Rc::clone(&live) }, BorrowedGuard { live })
    }
}

/// Backing memory for an external [`Block`]: allocated by the heap, taken over from a Rust `Vec<u8>`, or borrowed
/// from an external owner gated by a [`BorrowedGuard`].
/// Kept as raw pointer parts so moving the `Block` inside `BTreeMap` never retags a unique `Box` under Miri.
enum Backing {
    Raw { bytes: *mut u8, layout: Layout },
    Vec { ptr: *mut u8, len: usize, cap: usize },
    Borrowed { ptr: *mut u8, len: usize, live: Rc<Cell<bool>> },
}

/// Bytes outside the spaces, zeroed when allocated by the heap, preserving caller contents when taken over, or
/// viewing externally owned storage while its guard is live.
struct Block {
    backing: Backing,
}

impl Block {
    fn new(room: usize) -> Result<Self, OutOfMemory> {
        assert!(room > 0);
        let layout = Layout::from_size_align(room, 8).map_err(|_| OutOfMemory)?;
        // SAFETY: the layout is not empty.
        let bytes = unsafe { alloc_zeroed(layout) };
        if bytes.is_null() {
            return Err(OutOfMemory);
        }
        Ok(Block { backing: Backing::Raw { bytes, layout } })
    }

    /// Takes ownership of a non-empty `Vec<u8>` without copying its buffer.
    fn from_vec(vec: Vec<u8>) -> Self {
        debug_assert!(!vec.is_empty() && vec.capacity() > 0);
        let mut vec = ManuallyDrop::new(vec);
        let (ptr, len, cap) = (vec.as_mut_ptr(), vec.len(), vec.capacity());
        Block { backing: Backing::Vec { ptr, len, cap } }
    }

    /// Wraps a borrowed external span without owning or deallocating its storage.
    fn borrowed(span: BorrowedSpan) -> Self {
        Block { backing: Backing::Borrowed { ptr: span.ptr, len: span.len, live: span.live } }
    }

    fn is_live(&self) -> bool {
        match &self.backing {
            Backing::Borrowed { live, .. } => live.get(),
            Backing::Raw { .. } | Backing::Vec { .. } => true,
        }
    }

    /// Initialised byte capacity exposed to JS (`len` for a taken-over `Vec`, so uninit slack is never exposed).
    fn room(&self) -> usize {
        match self.backing {
            Backing::Raw { layout, .. } => layout.size(),
            Backing::Vec { len, .. } | Backing::Borrowed { len, .. } => len,
        }
    }

    /// Total external bytes accounted against the heap and external buffer limit.
    fn allocated_bytes(&self) -> usize {
        match self.backing {
            Backing::Raw { layout, .. } => layout.size(),
            Backing::Vec { cap, .. } => cap,
            Backing::Borrowed { .. } => 0,
        }
    }

    fn as_mut_ptr(&self) -> *mut u8 {
        match self.backing {
            Backing::Raw { bytes, .. } => bytes,
            Backing::Vec { ptr, .. } | Backing::Borrowed { ptr, .. } => ptr,
        }
    }

    /// Gives back what is past the first `room` bytes, which may move. Keeps it all if the system will not have it.
    fn shrink(&mut self, room: usize) {
        assert!(0 < room && room <= self.room());
        match &mut self.backing {
            Backing::Raw { bytes, layout } => {
                let next = Layout::from_size_align(room, layout.align()).expect("less than a size that was good");
                // SAFETY: `bytes` was allocated with `layout`, and `room` is neither 0 nor more than its size. If
                // this returns null, nothing has changed. If not, the old block is gone and `bytes` is not used again.
                let moved = unsafe { realloc(*bytes, *layout, room) };
                if !moved.is_null() {
                    *bytes = moved;
                    *layout = next;
                }
            }
            Backing::Vec { ptr, len, cap } => {
                // SAFETY: `(*ptr, *len, *cap)` came from `ManuallyDrop::new(vec)` and no live slice exists.
                let mut vec = unsafe { Vec::from_raw_parts(*ptr, *len, *cap) };
                vec.truncate(room);
                vec.shrink_to_fit();
                let mut vec = ManuallyDrop::new(vec);
                *ptr = vec.as_mut_ptr();
                *len = vec.len();
                *cap = vec.capacity();
            }
            Backing::Borrowed { .. } => unreachable!("borrowed blocks are not resizable"),
        }
    }

    fn address(&self) -> u64 {
        self.as_mut_ptr().expose_provenance() as u64
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        match self.backing {
            Backing::Raw { bytes, layout } => {
                // SAFETY: `bytes` was allocated with `layout`, in `new` or in `shrink`, and is freed only here.
                unsafe { dealloc(bytes, layout) };
            }
            Backing::Vec { ptr, len, cap } => {
                // SAFETY: `(ptr, len, cap)` came from a Rust `Vec<u8>` and is reconstructed only here.
                drop(unsafe { Vec::from_raw_parts(ptr, len, cap) });
            }
            Backing::Borrowed { .. } => {}
        }
    }
}

/// What an object holds outside the spaces.
#[derive(Default)]
struct Held {
    block: Option<Block>,
    /// Its maximum, once that is counted.
    maximum: u64,
}

/// What every object holds that has a block or a maximum, by the object's address.
#[derive(Default)]
pub(crate) struct Blocks {
    held: BTreeMap<u64, Held>,
    /// The sum of the maximums in `held`.
    maximums: u64,
    /// Total bytes held in external blocks (counted separately against `Config::max_external_bytes`).
    pub(crate) external_bytes: usize,
}

impl Blocks {
    /// Frees what the objects without a mark hold, before the sweep clears the marks. Returns the bytes of their blocks.
    pub(crate) fn sweep(&mut self) -> usize {
        let mut freed = 0;
        let maximums = &mut self.maximums;
        let external = &mut self.external_bytes;
        self.held.retain(|&owner, held| {
            // SAFETY: an owner is an object of the old space. It loses its entry in the sweep that finds it dead, so its
            // header is still there.
            let live = unsafe { space::read(owner) } & MARKED != 0;
            if !live {
                let bytes = held.block.as_ref().map_or(0, Block::allocated_bytes);
                freed += bytes;
                *external -= bytes;
                *maximums -= held.maximum;
            }
            live
        });
        freed
    }
}

impl<W: Word> Heap<W> {
    /// The address of a bytes object. `None` for any other value.
    fn bytes_at(&self, object: W) -> Option<u64> {
        let (addr, header) = self.object_at(object)?;
        (header & BYTES != 0).then_some(addr)
    }

    /// One of the object's own words. `addr` is from `bytes_at`, and nothing was allocated or collected since.
    fn own(&self, addr: u64, word: u64) -> u64 {
        // SAFETY: a bytes object has `OWN_WORDS` words after its header, and `word` is one of the constants above.
        unsafe { space::read(addr + (HEADER_WORDS as u64 + word) * 8) }
    }

    fn set_own(&self, addr: u64, word: u64, value: u64) {
        // SAFETY: as in `own`.
        unsafe { space::write(addr + (HEADER_WORDS as u64 + word) * 8, value) };
    }

    fn borrowed_is_live(&self, addr: u64) -> bool {
        self.old
            .borrow()
            .blocks
            .held
            .get(&addr)
            .and_then(|held| held.block.as_ref())
            .is_some_and(Block::is_live)
    }

    /// Where `count` bytes from `at` are, if the object is long enough for all of them.
    fn span(&self, object: W, at: u64, count: u64) -> Option<usize> {
        let (addr, header) = self.object_at(object)?;
        if header & BYTES == 0 {
            return None;
        }
        if header & BORROWED != 0 && !self.borrowed_is_live(addr) {
            return None;
        }
        if at.checked_add(count)? > self.own(addr, LENGTH) {
            return None;
        }
        let first = match self.own(addr, PLACE) {
            0 => addr + (HEADER_WORDS + OWN_WORDS) as u64 * 8,
            block => block,
        };
        Some((first + at) as usize)
    }

    pub fn bytes_info(&self, object: W) -> Option<BytesInfo> {
        let (addr, header) = self.object_at(object)?;
        if header & BYTES == 0 {
            return None;
        }
        if header & BORROWED != 0 && !self.borrowed_is_live(addr) {
            return Some(BytesInfo { length: 0, maximum: None, detached: true });
        }
        let maximum = self.own(addr, MAXIMUM);
        Some(BytesInfo {
            length: self.own(addr, LENGTH),
            maximum: (maximum & RESIZABLE != 0).then_some(maximum & !FLAGS),
            detached: maximum & DETACHED != 0,
        })
    }

    /// Whether JS may detach or transfer this bytes object (`false` for externally borrowed spans such as
    /// `WebAssembly.Memory.buffer`).
    pub fn is_bytes_transferable(&self, object: W) -> bool {
        self.object_at(object).is_some_and(|(_, header)| header & BYTES != 0 && header & BORROWED == 0)
    }

    /// The `N` bytes from `at`. `None`, as from every method here, if `object` is not a bytes object or ends before
    /// them. A caller has looked at the length itself; this is the second look.
    #[inline]
    pub fn read_bytes<const N: usize>(&self, object: W, at: u64) -> Option<[u8; N]> {
        self.lent.assert_no_writer();
        let from = self.span(object, at, N as u64)?;
        let mut read = [0; N];
        // SAFETY: `span` found `N` bytes of a live object there, all initialised. No `&mut` to them exists: nothing
        // is lent to a writer. `read` is a local of `N` bytes.
        unsafe { std::ptr::copy_nonoverlapping(std::ptr::with_exposed_provenance(from), read.as_mut_ptr(), N) };
        Some(read)
    }

    /// Stores `bytes` from `at` on; `false`, and nothing is stored, if the object ends before that.
    #[inline]
    pub fn write_bytes<const N: usize>(&self, object: W, at: u64, bytes: [u8; N]) -> bool {
        self.lent.assert_none("a write");
        let Some(to) = self.span(object, at, N as u64) else { return false };
        // SAFETY: as in `read_bytes`, and no reference to the bytes exists: nothing is lent.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), std::ptr::with_exposed_provenance_mut(to), N) };
        true
    }

    /// Lends `f` `count` bytes from `at` on, without a copy. While `f` runs, allocating, collecting and writing panic.
    pub fn lend_bytes<R>(&self, object: W, at: u64, count: u64, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        let from = self.span(object, at, count)?;
        let _lent = Lent::to_reader(&self.lent);
        // SAFETY: `span` found `count` initialised bytes there, fewer than an allocation can have. Until `f` returns
        // nothing writes, moves or frees them: whatever could asks `lent` first, and `to_reader` panicked if they were
        // lent to a writer.
        Some(f(unsafe { std::slice::from_raw_parts(std::ptr::with_exposed_provenance(from), count as usize) }))
    }

    /// As [`Heap::lend_bytes`], for a caller that writes. Reading and lending bytes panic as well while `f` runs.
    pub fn lend_bytes_mut<R>(&self, object: W, at: u64, count: u64, f: impl FnOnce(&mut [u8]) -> R) -> Option<R> {
        let to = self.span(object, at, count)?;
        let _lent = Lent::to_writer(&self.lent);
        // SAFETY: as in `lend_bytes`. This is the only reference to the bytes: `to_writer` panicked if anything
        // was lent, and until `f` returns nothing else reads or lends the bytes of any object.
        Some(f(unsafe { std::slice::from_raw_parts_mut(std::ptr::with_exposed_provenance_mut(to), count as usize) }))
    }

    /// Copies `count` bytes from one place to another, which may overlap. `false`, and nothing is copied, if either
    /// object ends before that.
    pub fn copy_bytes(&self, from: (W, u64), to: (W, u64), count: u64) -> bool {
        self.lent.assert_none("a write");
        let places = self.span(from.0, from.1, count).zip(self.span(to.0, to.1, count));
        let Some((from, to)) = places else { return false };
        // SAFETY: `span` found `count` bytes at both places, those at `from` initialised, and nothing is lent. `copy`
        // allows an overlap.
        unsafe {
            std::ptr::copy::<u8>(
                std::ptr::with_exposed_provenance(from),
                std::ptr::with_exposed_provenance_mut(to),
                count as usize,
            );
        }
        true
    }

    /// Takes the bytes away for good. A block is freed at once, whoever still points at the object. `false` if they
    /// were taken before, or this is no bytes object.
    pub fn detach_bytes(&self, object: W) -> bool {
        self.lent.assert_none("detaching");
        let Some((addr, header)) = self.object_at(object).filter(|(_, h)| h & BYTES != 0) else { return false };
        if self.own(addr, MAXIMUM) & DETACHED != 0 {
            return false;
        }
        let was_live = header & BORROWED == 0 || self.borrowed_is_live(addr);
        drop(self.take_block(addr));
        self.strip(addr);
        was_live
    }

    /// Leaves the object without bytes and its maximum no longer counted. A block is no longer in the table.
    fn strip(&self, addr: u64) {
        let mut old = self.old.borrow_mut();
        if let Some(held) = old.blocks.held.remove(&addr) {
            assert!(held.block.is_none(), "a block that is still counted");
            old.blocks.maximums -= held.maximum;
        }
        let resizable = self.own(addr, MAXIMUM) & RESIZABLE;
        self.set_own(addr, LENGTH, 0);
        self.set_own(addr, MAXIMUM, DETACHED | resizable);
        self.set_own(addr, ROOM, 0);
        self.set_own(addr, PLACE, 0);
    }

    fn take_block(&self, owner: u64) -> Option<Block> {
        let mut old = self.old.borrow_mut();
        let block = old.blocks.held.get_mut(&owner)?.block.take()?;
        let bytes = block.allocated_bytes();
        old.blocks.external_bytes -= bytes;
        old.count_block(-(bytes as isize));
        Some(block)
    }

    /// Gives `owner`, an object of the old space, a block in place of any it has.
    fn give_block(&self, owner: u64, block: Block) {
        drop(self.take_block(owner));
        let (room, allocated, place) = (block.room(), block.allocated_bytes(), block.address());
        let mut old = self.old.borrow_mut();
        old.blocks.external_bytes += allocated;
        old.count_block(allocated as isize);
        old.blocks.held.entry(owner).or_default().block = Some(block);
        self.set_own(owner, ROOM, room as u64);
        self.set_own(owner, PLACE, place);
    }

    /// Bytes currently held in external buffer blocks (counted against `Config::max_external_bytes`).
    pub fn external_bytes(&self) -> usize {
        self.old.borrow().blocks.external_bytes
    }

    /// Fails if external buffer bytes cannot grow by `more` within `Config::max_external_bytes`. May collect.
    fn room_for_external(&self, more: usize) -> Result<(), OutOfMemory> {
        let limit = self.config.max_external_bytes;
        let over = || self.old.borrow().blocks.external_bytes.saturating_add(more) > limit;
        if more > 0 && over() {
            if more <= limit {
                self.collect();
            }
            if over() {
                return Err(OutOfMemory);
            }
        }
        Ok(())
    }

    /// Makes the block of `owner` no longer than its first `room` bytes.
    fn shrink_block(&self, owner: u64, room: u64) {
        let Some(mut block) = self.take_block(owner) else { return };
        if room > 0 {
            block.shrink(room as usize);
            self.give_block(owner, block);
        } else {
            self.set_own(owner, ROOM, 0);
            self.set_own(owner, PLACE, 0);
        }
    }

    /// Fails if the maximums cannot come to `more` than now. May collect.
    fn room_for_maximum(&self, more: u64) -> Result<(), OutOfMemory> {
        let most = self.config.max_all_maximums;
        let over = || self.old.borrow().blocks.maximums.saturating_add(more) > most;
        if more > 0 && over() {
            // Were there no other, it would still be too much.
            if more <= most {
                self.collect();
            }
            if over() {
                return Err(OutOfMemory);
            }
        }
        Ok(())
    }

    /// Counts the maximum of `owner`, a new object of the old space. There was room for it.
    fn count_maximum(&self, owner: u64, maximum: u64) {
        let mut old = self.old.borrow_mut();
        old.blocks.held.entry(owner).or_default().maximum = maximum;
        old.blocks.maximums += maximum;
    }

    /// A block, once there is room for it under the heap's limits. May collect.
    fn new_block(&self, room: u64) -> Result<Block, OutOfMemory> {
        let room = usize::try_from(room).map_err(|_| OutOfMemory)?;
        self.room_for_external(room)?;
        self.make_room(room)?;
        let block = Block::new(room)?;
        let mut counters = self.counters.get();
        counters.allocated_bytes += room as u64;
        self.counters.set(counters);
        Ok(block)
    }
}

impl<W: Word> Scope<'_, W> {
    /// Allocates a bytes object of `length` zero bytes. With a `maximum` its length can be changed up to that; the
    /// maximum itself takes no memory. May collect. Fails at the heap's limits, when the system has no memory, and for a
    /// length above the maximum.
    pub fn alloc_bytes(&self, kind: u16, length: u64, maximum: Option<u64>) -> Result<Local<'_>, OutOfMemory> {
        let heap = self.heap();
        heap.room_for_maximum(maximum.unwrap_or(0))?;
        let object = self.alloc_uncounted(kind, length, maximum)?;
        self.count(object, maximum);
        Ok(object)
    }

    fn count(&self, object: Local, maximum: Option<u64>) {
        if let Some(maximum) = maximum {
            let heap = self.heap();
            heap.count_maximum(heap.bytes_at(self.get(object)).expect("a bytes object"), maximum);
        }
    }

    /// As [`Scope::alloc_bytes`], but its maximum is not counted yet.
    fn alloc_uncounted(&self, kind: u16, length: u64, maximum: Option<u64>) -> Result<Local<'_>, OutOfMemory> {
        let limit = maximum.unwrap_or(length);
        if length > limit || limit & FLAGS != 0 {
            return Err(OutOfMemory);
        }
        let heap = self.heap();
        let inline = maximum.is_none() && length <= INLINE;
        let words = OWN_WORDS + if inline { length.div_ceil(8) as usize } else { 0 };
        let object = self.alloc_with(kind, words as u32, BYTES, !inline)?;
        let addr = heap.bytes_at(self.get(object)).expect("a new bytes object");
        heap.set_own(addr, MAXIMUM, limit | if maximum.is_some() { RESIZABLE } else { 0 });
        if inline {
            heap.set_own(addr, ROOM, length);
        } else if length > 0 {
            // The object is old, so it is still at `addr` if this collects.
            heap.give_block(addr, heap.new_block(length)?);
        }
        heap.set_own(addr, LENGTH, length);
        Ok(object)
    }

    /// Takes ownership of a Rust `Vec<u8>` as a bytes object without copying its contents. On `Err`, the caller's
    /// `Vec<u8>` is returned untouched. Respects both `Config::max_external_bytes` and `Config::max_old_bytes`.
    pub fn take_bytes(
        &self,
        kind: u16,
        bytes: Vec<u8>,
        maximum: Option<u64>,
    ) -> Result<Local<'_>, (OutOfMemory, Vec<u8>)> {
        let length = bytes.len() as u64;
        let limit = maximum.unwrap_or(length);
        if length > limit || limit & FLAGS != 0 {
            return Err((OutOfMemory, bytes));
        }
        let heap = self.heap();
        if let Err(err) = heap.room_for_maximum(maximum.unwrap_or(0)) {
            return Err((err, bytes));
        }
        if bytes.is_empty() {
            return match self.alloc_uncounted(kind, 0, maximum) {
                Ok(object) => {
                    self.count(object, maximum);
                    Ok(object)
                }
                Err(err) => Err((err, bytes)),
            };
        }
        let cap = bytes.capacity();
        if let Err(err) = heap.room_for_external(cap).and_then(|()| heap.make_room(cap)) {
            return Err((err, bytes));
        }
        let object = match self.alloc_with(kind, OWN_WORDS as u32, BYTES, true) {
            Ok(object) => object,
            Err(err) => return Err((err, bytes)),
        };
        let addr = heap.bytes_at(self.get(object)).expect("a new bytes object");
        heap.set_own(addr, MAXIMUM, limit | if maximum.is_some() { RESIZABLE } else { 0 });
        heap.give_block(addr, Block::from_vec(bytes));
        heap.set_own(addr, LENGTH, length);
        let mut counters = heap.counters.get();
        counters.allocated_bytes += cap as u64;
        heap.counters.set(counters);
        self.count(object, maximum);
        Ok(object)
    }

    /// Allocates an old-space non-transferable bytes object viewing externally owned memory in `span`.
    /// The backing memory is never freed by the heap and automatically appears detached once the span's
    /// [`BorrowedGuard`] is dropped or detached.
    pub fn borrow_bytes(&self, kind: u16, span: BorrowedSpan) -> Result<Local<'_>, OutOfMemory> {
        let heap = self.heap();
        let len = span.len as u64;
        if len & FLAGS != 0 {
            return Err(OutOfMemory);
        }
        let object = self.alloc_with(kind, OWN_WORDS as u32, BYTES | BORROWED, true)?;
        let addr = heap.bytes_at(self.get(object)).expect("a new borrowed bytes object");
        heap.set_own(addr, MAXIMUM, len);
        heap.give_block(addr, Block::borrowed(span));
        heap.set_own(addr, LENGTH, len);
        Ok(object)
    }

    /// Changes the length. New bytes are zero, also where there were others before. `Ok(false)`, and nothing changes,
    /// for an object that was not made to change, one that is detached, and a length above the maximum. May collect.
    pub fn set_bytes_length(&self, object: Local, length: u64) -> Result<bool, OutOfMemory> {
        let heap = self.heap();
        heap.lent.assert_none("changing a length");
        let value = self.get(object);
        let Some(addr) = heap.bytes_at(value) else { return Ok(false) };
        let limit = heap.own(addr, MAXIMUM);
        if limit & FLAGS != RESIZABLE || length > limit & !FLAGS {
            return Ok(false);
        }
        let (was, room) = (heap.own(addr, LENGTH), heap.own(addr, ROOM));
        if length < was {
            heap.lend_bytes_mut(value, length, was - length, |bytes| bytes.fill(0))
                .expect("the bytes up to the length");
            // At least half of the block goes back. Small steps give nothing back before a quarter is left: at the half, a
            // step down and one up again would copy it all each time.
            if length <= was / 2 || length <= room / 4 {
                heap.shrink_block(addr, length);
            }
        } else if length > room {
            heap.make_room(usize::try_from(length).map_err(|_| OutOfMemory)?)?;
            // Twice the room, so that growing in small steps does not copy each time. But of what the heap's limit leaves
            // no more than half: the rest of the program needs memory too, and as every step takes that much, there are
            // few until one is refused. The object is old and does not move.
            let left = heap.config.max_old_bytes.saturating_sub(heap.old.borrow().mapped_bytes()) as u64;
            let ample = room.saturating_mul(2).min(length + left.saturating_sub(length) / 2);
            let block = heap.new_block(ample.clamp(length, limit & !FLAGS)).or_else(|_| heap.new_block(length))?;
            if was > 0 {
                let from = heap.span(value, 0, was).expect("the bytes up to the length");
                // SAFETY: `was` initialised bytes of the object, into a block with room for more than that.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        std::ptr::with_exposed_provenance(from),
                        block.as_mut_ptr(),
                        was as usize,
                    )
                };
            }
            heap.give_block(addr, block);
        }
        heap.set_own(addr, LENGTH, length);
        Ok(true)
    }

    /// Moves the bytes to a new object of `length` bytes and detaches the old one: what does not fit is dropped, and
    /// what is new is zero. A block changes hands without a copy where it fits the new length. `Ok(None)` if the object
    /// is detached or no bytes object; after an `Err` it is as it was. May collect.
    pub fn transfer_bytes(
        &self,
        object: Local,
        length: u64,
        maximum: Option<u64>,
    ) -> Result<Option<Local<'_>>, OutOfMemory> {
        let heap = self.heap();
        heap.lent.assert_none("detaching");
        if !heap.is_bytes_transferable(self.get(object)) {
            return Ok(None);
        }
        let Some(info) = heap.bytes_info(self.get(object)).filter(|info| !info.detached) else { return Ok(None) };
        if maximum.is_some_and(|maximum| length > maximum) {
            return Err(OutOfMemory);
        }
        // The old one's goes when this is done.
        heap.room_for_maximum(maximum.unwrap_or(0).saturating_sub(info.maximum.unwrap_or(0)))?;
        let kind = self.kind(object);
        let from = heap.bytes_at(self.get(object)).expect("it was one just now");
        let room = heap.own(from, ROOM);
        // Not where a small rest would keep a large block.
        if heap.own(from, PLACE) != 0 && length <= room && length >= room / 2 {
            // Made without bytes, and old: it needs no more memory.
            let to = self.alloc_uncounted(kind, 0, Some(maximum.unwrap_or(length)))?;
            if length < info.length {
                heap.lend_bytes_mut(self.get(object), length, info.length - length, |rest| rest.fill(0));
            }
            let (from, to_at) = (heap.bytes_at(self.get(object)), heap.bytes_at(self.get(to)));
            let (from, to_at) = from.zip(to_at).expect("both are bytes objects");
            let block = heap.take_block(from).expect("its place is a block");
            heap.give_block(to_at, block);
            heap.strip(from);
            heap.set_own(to_at, LENGTH, length);
            if maximum.is_none() {
                heap.set_own(to_at, MAXIMUM, length);
            }
            self.count(to, maximum);
            return Ok(Some(to));
        }
        let to = self.alloc_uncounted(kind, length, maximum)?;
        assert!(
            heap.copy_bytes((self.get(object), 0), (self.get(to), 0), length.min(info.length)),
            "both are long enough"
        );
        heap.detach_bytes(self.get(object));
        self.count(to, maximum);
        Ok(Some(to))
    }
}
