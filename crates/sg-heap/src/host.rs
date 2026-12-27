//! Host-data objects: old-space objects carrying an arbitrary Rust payload (`Box<dyn Any>`) with queued finalization.
//!
//! A host-data object is allocated in the old space from birth (`old = true`), so its address never moves while it
//! lives, and its normal value slots remain traced by the collector (a DOM wrapper has ordinary properties and slots
//! alongside its Rust payload). When a full collection finds the object unmarked, its payload is moved into a dead
//! queue rather than dropped inside the collector: the embedder drains or releases the queue at a safe point, where
//! `Drop` implementations may freely touch the heap or DOM.

use crate::raw::Lent;
use crate::{space, Heap, Local, OutOfMemory, Scope, Word, HOST, MARKED};
use std::any::Any;
use std::collections::BTreeMap;

/// Host payloads owned by live old-space objects, plus collected payloads waiting for safe-point drop.
#[derive(Default)]
pub(crate) struct HostPayloads {
    held: BTreeMap<u64, Box<dyn Any>>,
    dead: Vec<Box<dyn Any>>,
}

impl HostPayloads {
    /// Moves unmarked owners' payloads into `dead` before `OldSpace::sweep` clears marks. Never drops a payload here.
    pub(crate) fn sweep(&mut self) {
        let held = std::mem::take(&mut self.held);
        for (owner, payload) in held {
            // SAFETY: every key in `held` is an old-space object whose header is intact until `sweep` clears marks.
            let live = unsafe { space::read(owner) } & MARKED != 0;
            if live {
                self.held.insert(owner, payload);
            } else {
                self.dead.push(payload);
            }
        }
    }
}

impl<W: Word> Heap<W> {
    /// The address of a host-data object, or `None` for any other value.
    fn host_at(&self, object: W) -> Option<u64> {
        let (addr, header) = self.object_at(object)?;
        (header & HOST != 0).then_some(addr)
    }

    /// Borrows the Rust payload attached to `object` while `f` runs. Returns `None` if `object` is not a host-data
    /// object or its payload was already taken. While `f` runs, allocating, collecting, and mutating host/bytes state
    /// panic via the heap's loan guard.
    pub fn with_host_data<R>(&self, object: W, f: impl FnOnce(&dyn Any) -> R) -> Option<R> {
        let addr = self.host_at(object)?;
        let _lent = Lent::to_reader(&self.lent);
        let old = self.old.borrow();
        let payload = old.host.held.get(&addr)?;
        Some(f(&**payload))
    }

    /// Detaches and returns the Rust payload owned by `object`, leaving its value slots intact.
    pub fn take_host_data(&self, object: W) -> Option<Box<dyn Any>> {
        self.lent.assert_none("taking host data");
        let addr = self.host_at(object)?;
        self.old.borrow_mut().host.held.remove(&addr)
    }

    /// How many collected host payloads are currently queued waiting for release.
    pub fn pending_finalizers(&self) -> usize {
        assert!(!self.collecting.get(), "reading pending finalizers during a collection");
        self.old.borrow().host.dead.len()
    }

    /// Removes and returns all collected host payloads so the caller can drop or inspect them outside GC.
    pub fn drain_finalized(&self) -> Vec<Box<dyn Any>> {
        assert!(!self.collecting.get(), "draining finalized host data during a collection");
        self.lent.assert_none("draining finalized host data");
        std::mem::take(&mut self.old.borrow_mut().host.dead)
    }

    /// Drops all collected host payloads at a safe point and returns how many were released.
    pub fn release_finalized(&self) -> usize {
        let dead = self.drain_finalized();
        let count = dead.len();
        drop(dead);
        count
    }
}

impl<W: Word> Scope<'_, W> {
    /// Allocates an old-space object with `slots` traced value slots and an attached Rust `payload`.
    /// The object never moves; if collected, `payload` is queued until [`Heap::release_finalized`] or
    /// [`Heap::drain_finalized`] (or when the heap itself drops).
    pub fn alloc_host(&self, kind: u16, slots: u32, payload: Box<dyn Any>) -> Result<Local<'_>, OutOfMemory> {
        let object = self.alloc_with(kind, slots, HOST, true)?;
        let addr = self.get(object).addr().expect("a new host object");
        self.heap().old.borrow_mut().host.held.insert(addr, payload);
        Ok(object)
    }
}
