//! Scopes and handles: the only way code outside this crate refers to a heap object.
//!
//! A raw word read out of a handle comes back only through [`Scope::checked`] and the other checked methods, which
//! refuse it unless an object of its sort starts at its address. [`Scope::immediate`] and
//! [`Scope::store_immediate`] take no pointer at all.

use crate::{header_kind, header_slots, Heap, OutOfMemory, Word, DATA};
use std::marker::PhantomData;

/// A rooted value: the index of a root slot. It lives as long as the scope that made it.
#[derive(Clone, Copy)]
pub struct Local<'s> {
    index: usize,
    scope: PhantomData<&'s ()>,
}

/// Owns the root slots made through it and drops them when it goes. Only the innermost open scope can make
/// handles; the others panic if asked.
pub struct Scope<'h, W: Word> {
    heap: &'h Heap<W>,
    base: usize,
    depth: usize,
}

/// A child scope that can hand one value to its parent.
pub struct Escapable<'p, W: Word> {
    scope: Scope<'p, W>,
    slot: Local<'p>,
}

impl<W: Word> Heap<W> {
    /// Opens the outermost scope; panics if one is open.
    pub fn scope(&self) -> Scope<'_, W> {
        assert_eq!(self.depth.get(), 0, "open an inner scope with `Scope::child`");
        self.open()
    }

    fn open(&self) -> Scope<'_, W> {
        let depth = self.depth.get() + 1;
        self.depth.set(depth);
        Scope { heap: self, base: self.roots.borrow().len(), depth }
    }
}

impl<W: Word> Drop for Scope<'_, W> {
    fn drop(&mut self) {
        self.heap.roots.borrow_mut().truncate(self.base);
        self.heap.depth.set(self.depth - 1);
    }
}

impl<'h, W: Word> Scope<'h, W> {
    pub fn heap(&self) -> &'h Heap<W> {
        self.heap
    }

    pub fn child(&self) -> Scope<'_, W> {
        self.assert_innermost();
        self.heap.open()
    }

    /// Opens a child scope whose `escape` returns a value into this one.
    pub fn escapable(&self) -> Escapable<'_, W> {
        let slot = self.root(W::EMPTY);
        Escapable { scope: self.child(), slot }
    }

    #[inline]
    pub(crate) fn assert_innermost(&self) {
        assert_eq!(self.heap.depth.get(), self.depth, "a child of this scope is still open");
    }

    #[inline]
    pub(crate) fn root(&self, value: W) -> Local<'_> {
        self.assert_innermost();
        let mut roots = self.heap.roots.borrow_mut();
        roots.push(value);
        Local { index: roots.len() - 1, scope: PhantomData }
    }

    /// Allocates an object with `slots` empty slots. May collect. Fails above [`MAX_SLOTS`](crate::MAX_SLOTS), at
    /// the heap's limit, or when the system has no memory.
    pub fn alloc(&self, kind: u16, slots: u32) -> Result<Local<'_>, OutOfMemory> {
        self.assert_innermost();
        Ok(self.root(W::pointer(kind, self.heap.alloc_raw(kind, slots, 0, false)?)))
    }

    /// Allocates a data object: `words` words, zero to start with, that the collector moves and never reads. Its
    /// slots are reached with [`Scope::data`] only. Otherwise as [`Scope::alloc`].
    pub fn alloc_data(&self, kind: u16, words: u32) -> Result<Local<'_>, OutOfMemory> {
        self.alloc_with(kind, words, DATA, false)
    }

    /// [`Heap::alloc_raw`], with a handle on the object.
    pub(crate) fn alloc_with(&self, kind: u16, words: u32, sort: u64, old: bool) -> Result<Local<'_>, OutOfMemory> {
        self.assert_innermost();
        Ok(self.root(W::pointer(kind, self.heap.alloc_raw(kind, words, sort, old)?)))
    }

    /// A handle on a value however it was come by: `None` if it is a pointer and no object is there.
    pub fn checked(&self, value: W) -> Option<Local<'_>> {
        if value.addr().is_some() {
            self.heap.object_at(value)?;
        }
        Some(self.root(value))
    }

    /// Word `index` of a data object; panics past the end or on another object.
    pub fn data(&self, object: Local, index: u32) -> u64 {
        self.heap.read_data(self.get(object), index).expect("a word of a data object")
    }

    pub fn set_data(&self, object: Local, index: u32, word: u64) {
        assert!(self.heap.write_data(self.get(object), index, word), "a word of a data object");
    }

    /// The object's shape word, 0 until it is set. Its meaning is the caller's.
    #[inline(always)]
    pub fn shape(&self, object: Local) -> u64 {
        self.heap.shape_raw(self.object(object))
    }

    #[inline(always)]
    pub fn set_shape(&self, object: Local, shape: u64) {
        self.heap.set_shape_raw(self.object(object), shape);
    }

    /// A handle on a value that is not a pointer; panics if it is one.
    pub fn immediate(&self, value: W) -> Local<'_> {
        assert!(value.addr().is_none(), "a raw pointer cannot be rooted");
        self.root(value)
    }

    /// The value in the handle. A pointer read this way is stale after the next allocation.
    #[inline]
    pub fn get(&self, local: Local) -> W {
        self.heap.roots.borrow()[local.index]
    }

    /// Whether two handles hold the same bits: for objects, whether they are one object. Not `===`: two NaNs are
    /// the same, and the integer 1 is not the double 1.0.
    #[inline]
    pub fn is_same(&self, a: Local, b: Local) -> bool {
        self.get(a).bits() == self.get(b).bits()
    }

    /// Makes `to` hold what `from` holds.
    #[inline]
    pub fn assign(&self, to: Local, from: Local) {
        let value = self.get(from);
        self.heap.roots.borrow_mut()[to.index] = value;
    }

    /// The object's address; panics if the handle holds an immediate.
    #[inline]
    fn object(&self, local: Local) -> u64 {
        self.get(local).addr().expect("the handle does not hold an object")
    }

    #[inline]
    pub fn kind(&self, object: Local) -> u16 {
        header_kind(self.heap.header_of(self.object(object)))
    }

    #[inline]
    pub fn slots(&self, object: Local) -> u32 {
        header_slots(self.heap.header_of(self.object(object))) as u32
    }

    /// The raw value in a slot; see [`Scope::get`] for how long a pointer lasts.
    #[inline]
    pub fn peek(&self, object: Local, index: u32) -> W {
        self.heap.load_raw(self.object(object), index)
    }

    /// A new handle on the value in a slot.
    #[inline]
    pub fn load(&self, object: Local, index: u32) -> Local<'_> {
        self.root(self.peek(object, index))
    }

    /// Makes `to` hold the value in a slot, without a new handle.
    #[inline]
    pub fn load_into(&self, to: Local, object: Local, index: u32) {
        let value = self.peek(object, index);
        self.heap.roots.borrow_mut()[to.index] = value;
    }

    #[inline]
    pub fn store(&self, object: Local, index: u32, value: Local) {
        self.heap.store_raw(self.object(object), index, self.get(value));
    }

    /// Stores a value that is not a pointer; panics if it is one.
    #[inline]
    pub fn store_immediate(&self, object: Local, index: u32, value: W) {
        assert!(value.addr().is_none(), "a raw pointer cannot be stored");
        self.heap.store_raw(self.object(object), index, value);
    }
}

impl<'p, W: Word> Escapable<'p, W> {
    pub fn scope(&self) -> &Scope<'p, W> {
        &self.scope
    }

    /// Closes the child scope and returns `value` as a handle of the parent. The child's handles borrow the
    /// child, so `f` picks one while it is open.
    pub fn escape(self, f: impl for<'s> FnOnce(&'s Scope<'p, W>) -> Local<'s>) -> Local<'p> {
        self.scope.assign(self.slot, f(&self.scope));
        self.slot
    }
}
