//! Bytes objects: what an `ArrayBuffer` and the views of it read and write.
//!
//! A bytes object starts with four words of the heap's own, which no other method reads or writes: how long it is,
//! how long it may get with two flags beside that, how many bytes are really there (its room), and where they are.
//! Up to [`INLINE`] bytes that never grow follow these words, and move with the object. Any others lie in a [`Block`]
//! that belongs to the object: the object is then old from birth, so it stays where it is, and the sweep that finds
//! it dead frees the block. Its bytes count as the old space's.
//!
//! Every access is checked against the length here, whatever length the caller goes by. The length is never more than
//! the room, and the bytes between the two are zero.

use crate::raw::Lent;
use crate::{space, Heap, Local, OutOfMemory, Scope, Word, BYTES, HEADER_WORDS, LARGE_BYTES, MARKED};
use std::alloc::{alloc_zeroed, dealloc, Layout};
use std::collections::BTreeMap;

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

/// Bytes outside the spaces, zero to start with.
struct Block {
    bytes: *mut u8,
    layout: Layout,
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
        Ok(Block { bytes, layout })
    }

    fn address(&self) -> u64 {
        self.bytes.expose_provenance() as u64
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        // SAFETY: `bytes` was allocated with `layout` in `new` and is freed only here.
        unsafe { dealloc(self.bytes, self.layout) };
    }
}

/// The blocks, by the address of the object each belongs to.
#[derive(Default)]
pub(crate) struct Blocks(BTreeMap<u64, Block>);

impl Blocks {
    /// Frees the blocks of the objects without a mark, before the sweep clears the marks. Returns their bytes.
    pub(crate) fn sweep(&mut self) -> usize {
        let mut freed = 0;
        self.0.retain(|&owner, block| {
            // SAFETY: an owner is an object of the old space. It loses its block in the sweep that finds it dead, so
            // its header is still there.
            let live = unsafe { space::read(owner) } & MARKED != 0;
            if !live {
                freed += block.layout.size();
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

    /// Where `count` bytes from `at` are, if the object is long enough for all of them.
    fn span(&self, object: W, at: u64, count: u64) -> Option<usize> {
        let addr = self.bytes_at(object)?;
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
        let addr = self.bytes_at(object)?;
        let maximum = self.own(addr, MAXIMUM);
        Some(BytesInfo {
            length: self.own(addr, LENGTH),
            maximum: (maximum & RESIZABLE != 0).then_some(maximum & !FLAGS),
            detached: maximum & DETACHED != 0,
        })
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
        let Some(addr) = self.bytes_at(object) else { return false };
        if self.own(addr, MAXIMUM) & DETACHED != 0 {
            return false;
        }
        drop(self.take_block(addr));
        self.strip(addr);
        true
    }

    /// Leaves the object without bytes. A block is no longer in the table.
    fn strip(&self, addr: u64) {
        let resizable = self.own(addr, MAXIMUM) & RESIZABLE;
        self.set_own(addr, LENGTH, 0);
        self.set_own(addr, MAXIMUM, DETACHED | resizable);
        self.set_own(addr, ROOM, 0);
        self.set_own(addr, PLACE, 0);
    }

    fn take_block(&self, owner: u64) -> Option<Block> {
        let mut old = self.old.borrow_mut();
        let block = old.blocks.0.remove(&owner)?;
        old.count_block(-(block.layout.size() as isize));
        Some(block)
    }

    /// Gives `owner`, an object of the old space, a block in place of any it has.
    fn give_block(&self, owner: u64, block: Block) {
        drop(self.take_block(owner));
        let (room, place) = (block.layout.size(), block.address());
        let mut old = self.old.borrow_mut();
        old.count_block(room as isize);
        old.blocks.0.insert(owner, block);
        self.set_own(owner, ROOM, room as u64);
        self.set_own(owner, PLACE, place);
    }

    /// A block, once there is room for it under the heap's limit. May collect.
    fn new_block(&self, room: u64) -> Result<Block, OutOfMemory> {
        let room = usize::try_from(room).map_err(|_| OutOfMemory)?;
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
    /// maximum itself takes no memory. May collect. Fails at the heap's limit, when the system has no memory, and for a
    /// length above the maximum.
    pub fn alloc_bytes(&self, kind: u16, length: u64, maximum: Option<u64>) -> Result<Local<'_>, OutOfMemory> {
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
        } else if length > room {
            // Twice the room, so that growing in small steps does not copy each time. It is old and does not move.
            let ample = length.max(room.saturating_mul(2)).min(limit & !FLAGS);
            let block = heap.new_block(ample).or_else(|_| heap.new_block(length))?;
            if was > 0 {
                let from = heap.span(value, 0, was).expect("the bytes up to the length");
                // SAFETY: `was` initialised bytes of the object, into a block with room for more than that.
                unsafe {
                    std::ptr::copy_nonoverlapping(std::ptr::with_exposed_provenance(from), block.bytes, was as usize)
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
        let Some(info) = heap.bytes_info(self.get(object)).filter(|info| !info.detached) else { return Ok(None) };
        if maximum.is_some_and(|maximum| length > maximum) {
            return Err(OutOfMemory);
        }
        let kind = self.kind(object);
        let from = heap.bytes_at(self.get(object)).expect("it was one just now");
        let room = heap.own(from, ROOM);
        // Not where a small rest would keep a large block.
        if heap.own(from, PLACE) != 0 && length <= room && length >= room / 2 {
            // Made without bytes, and old: it needs no more memory.
            let to = self.alloc_bytes(kind, 0, Some(maximum.unwrap_or(length)))?;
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
            return Ok(Some(to));
        }
        let to = self.alloc_bytes(kind, length, maximum)?;
        assert!(
            heap.copy_bytes((self.get(object), 0), (self.get(to), 0), length.min(info.length)),
            "both are long enough"
        );
        heap.detach_bytes(self.get(object));
        Ok(Some(to))
    }
}
