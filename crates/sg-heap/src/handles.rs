//! Scopes and handles: the only way code outside this crate refers to a heap object.
//!
//! A raw word can be read out of a handle but never turned back into one unless it is an immediate, so a stale
//! pointer cannot re-enter the heap from safe code.

use crate::{header_kind, header_slots, Heap, OutOfMemory, Word};
use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;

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

/// A root that lives until it is dropped, for what outlives every scope. It belongs to one heap.
pub struct Global<W: Word> {
    slots: Rc<RefCell<GlobalSlots<W>>>,
    index: usize,
}

/// The globals' root slots. A heap and its globals share one, so a global can free its slot when it is dropped.
pub(crate) struct GlobalSlots<W> {
    /// Every pointer in here is to a live object of the heap; a free slot holds `EMPTY`.
    pub(crate) values: Vec<W>,
    /// Which slots `Heap::collect_with` may empty.
    pub(crate) weak: Vec<bool>,
    free: Vec<usize>,
}

impl<W> Default for GlobalSlots<W> {
    fn default() -> Self {
        GlobalSlots { values: Vec::new(), weak: Vec::new(), free: Vec::new() }
    }
}

impl<W: Word> Global<W> {
    /// The global's slot, if it is one of `slots`.
    pub(crate) fn index_in(&self, slots: &Rc<RefCell<GlobalSlots<W>>>) -> Option<usize> {
        Rc::ptr_eq(&self.slots, slots).then_some(self.index)
    }
}

impl<W: Word> Drop for Global<W> {
    fn drop(&mut self) {
        let mut slots = self.slots.borrow_mut();
        slots.values[self.index] = W::EMPTY;
        slots.free.push(self.index);
    }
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

    fn assert_innermost(&self) {
        assert_eq!(self.heap.depth.get(), self.depth, "a child of this scope is still open");
    }

    fn root(&self, value: W) -> Local<'_> {
        self.assert_innermost();
        let mut roots = self.heap.roots.borrow_mut();
        roots.push(value);
        Local { index: roots.len() - 1, scope: PhantomData }
    }

    /// Allocates an object with `slots` empty slots. May collect. Fails above [`MAX_SLOTS`](crate::MAX_SLOTS), at
    /// the heap's limit, or when the system has no memory.
    pub fn alloc(&self, kind: u16, slots: u32) -> Result<Local<'_>, OutOfMemory> {
        self.assert_innermost();
        Ok(self.root(W::pointer(kind, self.heap.alloc_raw(kind, slots)?)))
    }

    /// A handle on a value that is not a pointer; panics if it is one.
    pub fn immediate(&self, value: W) -> Local<'_> {
        assert!(value.addr().is_none(), "a raw pointer cannot be rooted");
        self.root(value)
    }

    /// The value in the handle. A pointer read this way is stale after the next allocation.
    pub fn get(&self, local: Local) -> W {
        self.heap.roots.borrow()[local.index]
    }

    /// Whether two handles hold the same bits: for objects, whether they are one object. Not `===`: two NaNs are
    /// the same, and the integer 1 is not the double 1.0.
    pub fn is_same(&self, a: Local, b: Local) -> bool {
        self.get(a).bits() == self.get(b).bits()
    }

    /// A new global holding what `value` holds.
    pub fn global(&self, value: Local) -> Global<W> {
        self.new_global(value, false)
    }

    /// A global that `Heap::collect_with` empties when nothing else reaches its object. Every other collection
    /// treats it as a global.
    pub fn weak_global(&self, value: Local) -> Global<W> {
        self.new_global(value, true)
    }

    fn new_global(&self, value: Local, weak: bool) -> Global<W> {
        let value = self.get(value);
        let mut slots = self.heap.globals.borrow_mut();
        let index = match slots.free.pop() {
            Some(index) => index,
            None => {
                slots.values.push(W::EMPTY);
                slots.weak.push(false);
                slots.values.len() - 1
            }
        };
        (slots.values[index], slots.weak[index]) = (value, weak);
        Global { slots: Rc::clone(&self.heap.globals), index }
    }

    /// A new handle on what the global holds.
    pub fn local(&self, global: &Global<W>) -> Local<'_> {
        self.root(self.slots_of(global).borrow().values[global.index])
    }

    /// Makes the global hold what `value` holds.
    pub fn set_global(&self, global: &Global<W>, value: Local) {
        self.slots_of(global).borrow_mut().values[global.index] = self.get(value);
    }

    /// The global's slots; panics if it belongs to another heap, whose pointers mean nothing here.
    fn slots_of<'g>(&self, global: &'g Global<W>) -> &'g RefCell<GlobalSlots<W>> {
        assert!(Rc::ptr_eq(&global.slots, &self.heap.globals), "a global of another heap");
        &global.slots
    }

    /// The object's second header word. It belongs to the object model: the collector moves it with the object
    /// and never reads it. 0 in a new object.
    pub fn meta(&self, object: Local) -> u64 {
        self.heap.meta_of(self.object(object))
    }

    pub fn set_meta(&self, object: Local, meta: u64) {
        self.heap.header_of(self.object(object));
        // SAFETY: `header_of` checked that the handle points at a live object; the shape word is its second word.
        unsafe { crate::space::write(self.object(object) + 8, meta) };
    }

    /// Makes `to` hold what `from` holds.
    pub fn assign(&self, to: Local, from: Local) {
        let value = self.get(from);
        self.heap.roots.borrow_mut()[to.index] = value;
    }

    /// The object's address; panics if the handle holds an immediate.
    fn object(&self, local: Local) -> u64 {
        self.get(local).addr().expect("the handle does not hold an object")
    }

    pub fn kind(&self, object: Local) -> u16 {
        header_kind(self.heap.header_of(self.object(object)))
    }

    pub fn slots(&self, object: Local) -> u32 {
        header_slots(self.heap.header_of(self.object(object))) as u32
    }

    /// The raw value in a slot; see [`Scope::get`] for how long a pointer lasts.
    pub fn peek(&self, object: Local, index: u32) -> W {
        self.heap.load_raw(self.object(object), index)
    }

    /// A new handle on the value in a slot.
    pub fn load(&self, object: Local, index: u32) -> Local<'_> {
        self.root(self.peek(object, index))
    }

    /// Makes `to` hold the value in a slot, without a new handle.
    pub fn load_into(&self, to: Local, object: Local, index: u32) {
        let value = self.peek(object, index);
        self.heap.roots.borrow_mut()[to.index] = value;
    }

    pub fn store(&self, object: Local, index: u32, value: Local) {
        self.heap.store_raw(self.object(object), index, self.get(value));
    }

    /// Stores a value that is not a pointer; panics if it is one.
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
