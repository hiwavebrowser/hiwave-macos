//! HIWAVE PATCH (append-buffer): strings that share one buffer with room at its ends, so adding a
//! piece to a long string copies the piece, not the string.
//!
//! The rules every `unsafe` block here relies on:
//! - A buffer's written part is `lo..hi`. It only widens, and a unit in it is never written again.
//! - A string is a fixed range inside its buffer's written part, and holds a reference to the buffer.
//! - So a borrowed [`JsStr`] stays valid while its string lives, whatever is added to the buffer.
//! - Only a string that reaches an end of the written part may be extended there; for any other, the
//!   units beyond it belong to another string, and it is copied to a new buffer.
//! - Neither type is `Send` or `Sync`: both hold a `NonNull`, as `JsString` does.

use crate::iter::CodePointsIter;
use crate::r#type::{InternalStringType, Latin1, Utf16};
use crate::vtable::JsStringVTable;
use crate::{JsStr, JsStrVariant, JsString, JsStringKind, alloc_overflow, work};
use std::alloc::{Layout, alloc, dealloc, handle_alloc_error};
use std::borrow::Borrow;
use std::cell::Cell;
use std::marker::PhantomData;
use std::process::abort;
use std::ptr::{self, NonNull};

/// The most room, in code units, given to one end of a buffer.
const MAX_ROOM: usize = 1 << 26;

/// The header of a buffer; `capacity` units of `T::Byte` follow it.
#[repr(C)]
struct Buffer {
    refcount: Cell<usize>,
    capacity: usize,
    lo: Cell<usize>,
    hi: Cell<usize>,
}

impl Buffer {
    fn layout<T: InternalStringType>(capacity: usize) -> Option<Layout> {
        let units = Layout::array::<T::Byte>(capacity).ok()?;
        let (layout, offset) = Layout::new::<Self>().extend(units).ok()?;
        debug_assert_eq!(offset, size_of::<Self>());
        Some(layout)
    }

    /// Allocates a buffer whose written part is `lo..hi`. The caller must write it before use.
    fn allocate<T: InternalStringType>(capacity: usize, lo: usize, hi: usize) -> NonNull<Self> {
        let Some(layout) = Self::layout::<T>(capacity) else {
            alloc_overflow()
        };
        // SAFETY: the layout holds the header, so its size is not zero.
        let Some(buffer) = NonNull::new(unsafe { alloc(layout) }.cast::<Self>()) else {
            handle_alloc_error(layout)
        };
        // SAFETY: the allocation is new, aligned for the header and at least as large.
        unsafe {
            buffer.write(Self {
                refcount: Cell::new(1),
                capacity,
                lo: Cell::new(lo),
                hi: Cell::new(hi),
            });
        }
        buffer
    }

    /// The buffer's first unit. Made from the allocation's own pointer, not from a reference to the
    /// header, so it may reach every unit.
    fn units<T: InternalStringType>(this: NonNull<Self>) -> *mut T::Byte {
        // SAFETY: the units start right after the header (checked in `layout`), in the allocation.
        unsafe { this.as_ptr().add(1).cast() }
    }
}

/// A string that is a range of a [`Buffer`].
#[repr(C)]
pub(crate) struct GrowableString<T: InternalStringType> {
    /// Embedded `VTable` - must be the first field for vtable dispatch.
    vtable: JsStringVTable,
    refcount: Cell<usize>,
    buffer: NonNull<Buffer>,
    /// The index in the buffer of the string's first unit; its length is in the vtable.
    start: usize,
    // Forces invariant contract.
    _marker: PhantomData<fn() -> T>,
}

/// Units free at each end of a string's buffer, or `None` where the string does not reach that end
/// of the written part.
#[derive(Clone, Copy, Default)]
struct Room {
    front: Option<usize>,
    back: Option<usize>,
}

impl<T: InternalStringType> GrowableString<T> {
    /// Makes the string `start..start + len` of `buffer`, taking over one reference to it.
    fn from_buffer(buffer: NonNull<Buffer>, start: usize, len: usize) -> JsString {
        let string = Box::new(Self {
            vtable: JsStringVTable {
                clone: growable_clone::<T>,
                drop: growable_drop::<T>,
                as_str: growable_as_str::<T>,
                code_points: growable_code_points::<T>,
                refcount: growable_refcount::<T>,
                len,
                kind: JsStringKind::Growable,
            },
            refcount: Cell::new(1),
            buffer,
            start,
            _marker: PhantomData,
        });
        // SAFETY: the pointer is to a struct that starts with its vtable, and the string owns it.
        unsafe { JsString::from_ptr(NonNull::from(Box::leak(string)).cast()) }
    }

    fn buffer(&self) -> &Buffer {
        // SAFETY: this string holds a reference to the buffer, so it is alive.
        unsafe { self.buffer.as_ref() }
    }

    fn room(&self) -> Room {
        let buffer = self.buffer();
        Room {
            front: (self.start == buffer.lo.get()).then_some(self.start),
            back: (self.start + self.vtable.len == buffer.hi.get())
                .then(|| buffer.capacity - buffer.hi.get()),
        }
    }

    /// Writes `before` and `after` around this string in its buffer and returns the whole.
    ///
    /// # Safety
    /// `front` and `back` are the lengths of `before` and `after`; where one is not zero, `room` has
    /// that much at that end. If `T` is Latin-1, so is every piece.
    unsafe fn extend<S: Borrow<JsString>>(
        &self,
        before: &[S],
        front: usize,
        after: &[S],
        back: usize,
    ) -> JsString {
        let (start, end) = (self.start - front, self.start + self.vtable.len + back);
        let buffer = self.buffer();
        let units = Buffer::units::<T>(self.buffer);
        // SAFETY: by the contract both ranges are inside the buffer and outside its written part, so
        // no string covers them, and the pieces are read from written parts or other allocations.
        unsafe {
            write::<T, S>(units.add(start), before);
            write::<T, S>(units.add(end - back), after);
        }
        if front != 0 {
            buffer.lo.set(start);
        }
        if back != 0 {
            buffer.hi.set(end);
        }
        let Some(strong) = buffer.refcount.get().checked_add(1) else {
            abort()
        };
        buffer.refcount.set(strong);
        Self::from_buffer(self.buffer, start, end - start)
    }

    /// Copies `parts`, `total` units, into a new buffer with this much room at its ends.
    ///
    /// # Safety
    /// `total` is the sum of the lengths. If `T` is Latin-1, so is every piece.
    unsafe fn copy<S: Borrow<JsString>>(
        parts: &[S],
        total: usize,
        front: usize,
        back: usize,
    ) -> JsString {
        let Some(capacity) = total.checked_add(front).and_then(|n| n.checked_add(back)) else {
            alloc_overflow()
        };
        let buffer = Buffer::allocate::<T>(capacity, front, front + total);
        // SAFETY: `front + total` units fit the new buffer, which no string covers yet.
        unsafe { write::<T, S>(Buffer::units::<T>(buffer).add(front), parts) };
        Self::from_buffer(buffer, front, total)
    }
}

/// Writes `parts` one after the other at `to`.
///
/// # Safety
/// `to` is valid for writing the sum of their lengths, and that range overlaps none of them. If `T` is
/// Latin-1, so is every piece.
unsafe fn write<T: InternalStringType, S: Borrow<JsString>>(mut to: *mut T::Byte, parts: &[S]) {
    let wide = T::KIND == JsStringKind::Utf16Sequence;
    for part in parts {
        let part = part.borrow().as_str();
        // SAFETY: by the contract `to` is valid for `part.len()` more units and does not overlap it;
        // `T::Byte` is `u16` when `wide`, else `u8`.
        unsafe {
            match part.variant() {
                JsStrVariant::Latin1(s) if wide => {
                    for (i, &byte) in s.iter().enumerate() {
                        to.cast::<u16>().add(i).write(u16::from(byte));
                    }
                }
                JsStrVariant::Latin1(s) => ptr::copy_nonoverlapping(s.as_ptr(), to.cast(), s.len()),
                JsStrVariant::Utf16(s) => {
                    debug_assert!(wide);
                    ptr::copy_nonoverlapping(s.as_ptr(), to.cast(), s.len());
                }
            }
            to = to.add(part.len());
        }
    }
}

/// Joins `parts`, `total` units together. Adds to the longest one's buffer where it can; else copies,
/// leaving room to grow if the other pieces are small beside the longest.
///
/// Copies stay linear in what is built: a copy happens when the result has grown by a fixed share
/// since the last one (by a quarter or more in this join, or past the room the last copy left).
pub(crate) fn concat<S: Borrow<JsString>>(parts: &[S], total: usize) -> JsString {
    let mut at = 0;
    let mut latin1 = true;
    for (i, part) in parts.iter().enumerate() {
        let part = part.borrow();
        latin1 &= part.as_str().is_latin1();
        if part.len() > parts[at].borrow().len() {
            at = i;
        }
    }
    let longest = parts[at].borrow();
    let added = total - longest.len();
    if added == 0 {
        return longest.clone();
    }
    let (before, after) = (&parts[..at], &parts[at + 1..]);
    let front: usize = before.iter().map(|s| s.borrow().len()).sum();
    let back = added - front;

    let mut room = Room::default();
    if longest.kind() == JsStringKind::Growable {
        let unit = if longest.as_str().is_latin1() { 1 } else { 2 };
        // SAFETY: the kind and the encoding were just checked.
        room = unsafe {
            if unit == 1 {
                longest.as_inner::<GrowableString<Latin1>>().room()
            } else {
                longest.as_inner::<GrowableString<Utf16>>().room()
            }
        };
        let fits =
            |need: usize, free: Option<usize>| need == 0 || free.is_some_and(|free| need <= free);
        if (unit == 2 || latin1) && fits(front, room.front) && fits(back, room.back) {
            work::joined(total, added * unit, || 0);
            // SAFETY: as above, and the room was just checked; pieces are Latin-1 if the buffer is.
            return unsafe {
                if unit == 1 {
                    longest
                        .as_inner::<GrowableString<Latin1>>()
                        .extend(before, front, after, back)
                } else {
                    longest
                        .as_inner::<GrowableString<Utf16>>()
                        .extend(before, front, after, back)
                }
            };
        }
    }

    if added > longest.len() / 4 {
        return JsString::concat_array(
            &parts
                .iter()
                .map(|s| s.borrow().as_str())
                .collect::<Vec<_>>(),
        );
    }
    // A string that has outgrown its buffer is being built, so it gets half its length again. The
    // first time, or if another string took the room, an eighth: it may never grow.
    let outgrown = (front == 0 || room.front.is_some()) && (back == 0 || room.back.is_some());
    let grow = (if outgrown { total / 2 } else { total / 8 }).min(MAX_ROOM);
    let new_room = |need: usize, free: Option<usize>| {
        if need != 0 {
            grow
        } else {
            free.unwrap_or(0).min(grow)
        }
    };
    let (front, back) = (new_room(front, room.front), new_room(back, room.back));
    let unit = if latin1 { 1 } else { 2 };
    work::joined(total, total * unit, || longest.len() * unit);
    // SAFETY: `total` is the sum of the lengths, and Latin-1 is chosen only if every piece is.
    unsafe {
        if latin1 {
            GrowableString::<Latin1>::copy(parts, total, front, back)
        } else {
            GrowableString::<Utf16>::copy(parts, total, front, back)
        }
    }
}

/// The capacity of the buffer a string is in, in code units.
#[cfg(test)]
pub(crate) fn capacity(string: &JsString) -> Option<usize> {
    // SAFETY: the kind is checked, and the header does not depend on the encoding.
    (string.kind() == JsStringKind::Growable).then(|| {
        unsafe { string.as_inner::<GrowableString<Latin1>>() }
            .buffer()
            .capacity
    })
}

fn growable_clone<T: InternalStringType>(vtable: NonNull<JsStringVTable>) -> JsString {
    // SAFETY: This is part of the correct vtable which is validated on construction.
    let this: &GrowableString<T> = unsafe { vtable.cast().as_ref() };
    let Some(strong) = this.refcount.get().checked_add(1) else {
        abort()
    };
    this.refcount.set(strong);
    // SAFETY: the pointer is a live string's, and the count includes the new handle.
    unsafe { JsString::from_ptr(vtable) }
}

fn growable_drop<T: InternalStringType>(vtable: NonNull<JsStringVTable>) {
    // SAFETY: This is part of the correct vtable which is validated on construction.
    let this: &GrowableString<T> = unsafe { vtable.cast().as_ref() };
    let Some(new) = this.refcount.get().checked_sub(1) else {
        abort()
    };
    this.refcount.set(new);
    if new != 0 {
        return;
    }
    let buffer = this.buffer;
    // SAFETY: that was the last handle, and the string was made by `Box` in `from_buffer`.
    drop(unsafe { Box::from_raw(vtable.cast::<GrowableString<T>>().as_ptr()) });
    // SAFETY: the string's reference to the buffer is still counted, so the buffer is alive.
    let header = unsafe { buffer.as_ref() };
    let Some(new) = header.refcount.get().checked_sub(1) else {
        abort()
    };
    header.refcount.set(new);
    if new == 0 {
        let Some(layout) = Buffer::layout::<T>(header.capacity) else {
            alloc_overflow()
        };
        // SAFETY: that was the last reference; `allocate` made the buffer with this layout.
        unsafe { dealloc(buffer.as_ptr().cast(), layout) };
    }
}

fn growable_as_str<T: InternalStringType>(vtable: NonNull<JsStringVTable>) -> JsStr<'static> {
    // SAFETY: This is part of the correct vtable which is validated on construction.
    let this: &GrowableString<T> = unsafe { vtable.cast().as_ref() };
    // SAFETY: the string's range is written, never written again, and alive while the string is;
    // `JsString::as_str` ties the result to the string.
    T::str_ctor(unsafe {
        std::slice::from_raw_parts(
            Buffer::units::<T>(this.buffer).add(this.start),
            this.vtable.len,
        )
    })
}

fn growable_code_points<T: InternalStringType>(
    vtable: NonNull<JsStringVTable>,
) -> CodePointsIter<'static> {
    CodePointsIter::new(growable_as_str::<T>(vtable))
}

/// `VTable` function for refcount, need to return an `Option<usize>`.
#[allow(clippy::unnecessary_wraps)]
fn growable_refcount<T: InternalStringType>(vtable: NonNull<JsStringVTable>) -> Option<usize> {
    // SAFETY: This is part of the correct vtable which is validated on construction.
    let this: &GrowableString<T> = unsafe { vtable.cast().as_ref() };
    Some(this.refcount.get())
}
