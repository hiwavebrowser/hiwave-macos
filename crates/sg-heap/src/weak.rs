//! Weak cells and ephemerons: weak references (`WeakRef`, `FinalizationRegistry`, DOM wrapper tables) and key-gated
//! strong references (`WeakMap`, `WeakSet`).
//!
//! Both kinds are allocated in the old space from birth (`old = true`), so their addresses never move while live:
//! - A **weak cell** (`WEAK`) has slot 0 as a weak target and optional slots `1..slots` as normal strongly traced
//!   value slots. When slot 0's target is collected, slot 0 is cleared to `W::EMPTY`. If allocated with `notify = true`
//!   (`WEAK_NOTIFY`), the cell is queued for [`Scope::drain_cleared_weak`] once a full collection confirms the cell
//!   itself is still live (never resurrecting a dead registry).
//! - An **ephemeron** (`EPHEMERON`) has slot 0 as a weak key and slots `1..slots` (`>= 1`) as dependent values kept
//!   alive only while both the ephemeron and its key are live. Both `scavenge()` and `collect()` run a fixpoint loop
//!   over ephemerons so chains (`k1 -> k2 -> k3`) and nested ephemerons stay live, while cycles reachable only from a
//!   dead key's value are broken and cleared to `W::EMPTY`.

use crate::{
    header_kind, header_slots, space, Heap, Local, OutOfMemory, Scavenge, Scope, Word, EPHEMERON, FORWARDED,
    HEADER_WORDS, MARKED, MAX_SLOTS, WEAK, WEAK_CLEARED, WEAK_NOTIFY, WEAK_YOUNG,
};

/// Live old-space weak cells and cleared-target notifications waiting for the embedder.
#[derive(Default)]
pub(crate) struct WeakState {
    pub(crate) cells: Vec<u64>,
    pub(crate) cleared: Vec<u64>,
}

impl WeakState {
    /// Drops unmarked weak cells and notifications before `OldSpace::sweep` clears marks.
    pub(crate) fn sweep(&mut self) {
        let is_live = |&addr: &u64| {
            // SAFETY: every entry is an old-space weak cell whose header is intact until `sweep` clears marks.
            unsafe { space::read(addr) & MARKED != 0 }
        };
        self.cells.retain(is_live);
        self.cleared.retain(is_live);
    }
}

impl<W: Word> Heap<W> {
    /// Updates forwarded young weak targets and clears dead young targets at the end of `scavenge()`.
    pub(crate) fn finish_weak_young(&self, pass: &mut Scavenge<'_, W>) {
        let mut next_weak_young = Vec::new();
        for cell in self.weak_young.take() {
            let header = self.header_of(cell);
            let slot0 = cell + HEADER_WORDS as u64 * 8;
            // SAFETY: `cell` is an old-space weak cell with slot 0.
            let target = W::from_bits(unsafe { space::read(slot0) });
            match target.addr() {
                Some(addr) if pass.from.contains(addr) => {
                    // SAFETY: `addr` was a live nursery object when this scavenge began.
                    let word = unsafe { space::read(addr) };
                    if word & FORWARDED != 0 {
                        let moved = pass.forward(target);
                        // SAFETY: update slot 0 to the target's new address.
                        unsafe { space::write(slot0, moved.bits()) };
                        if moved.addr().is_some_and(|a| pass.to.contains(a)) {
                            next_weak_young.push(cell);
                        } else {
                            // SAFETY: `cell` is live in old space.
                            unsafe { space::write(cell, header & !WEAK_YOUNG) };
                        }
                    } else {
                        // Dead young target: clear slot 0; defer notify until `collect()` confirms `cell` is live.
                        let next = (header & !WEAK_YOUNG) | if header & WEAK_NOTIFY != 0 { WEAK_CLEARED } else { 0 };
                        // SAFETY: `cell` is live in old space.
                        unsafe {
                            space::write(slot0, W::EMPTY.bits());
                            space::write(cell, next);
                        }
                    }
                }
                _ => {
                    // SAFETY: target was overwritten with an old object or immediate since insertion.
                    unsafe { space::write(cell, header & !WEAK_YOUNG) };
                }
            }
        }
        self.weak_young.replace(next_weak_young);
    }

    /// Clears unresolved marked ephemerons and clears live weak cells whose targets were not marked.
    /// Must run during `collect()` after the mark fixpoint finishes and before `unmark_nursery()` / `sweep()`.
    pub(crate) fn finish_weak_mark(&self, unresolved_ephemerons: Vec<u64>) {
        for eph in unresolved_ephemerons {
            let header = self.header_of(eph);
            let slots = header_slots(header) as u64;
            for i in 0..slots {
                // SAFETY: `eph` is a live marked ephemeron with `slots` slots.
                unsafe { space::write(eph + (HEADER_WORDS as u64 + i) * 8, W::EMPTY.bits()) };
            }
            if header & WEAK_YOUNG != 0 {
                // SAFETY: `eph` is live and its header is its first word.
                unsafe { space::write(eph, header & !WEAK_YOUNG) };
            }
        }

        let mut old = self.old.borrow_mut();
        let WeakState { cells, cleared } = &mut old.weak;
        for &cell in cells.iter() {
            // SAFETY: `cell` is an old-space weak cell whose header is intact until `sweep`.
            let header = unsafe { space::read(cell) };
            if header & MARKED == 0 {
                continue;
            }
            if header & WEAK_CLEARED != 0 {
                // SAFETY: `cell` is live; clear the pending flag now that we enqueue it.
                unsafe { space::write(cell, header & !WEAK_CLEARED) };
                cleared.push(cell);
                continue;
            }
            let slot0 = cell + HEADER_WORDS as u64 * 8;
            // SAFETY: every weak cell has at least 1 slot (slot 0 = weak target).
            let target = W::from_bits(unsafe { space::read(slot0) });
            if let Some(addr) = target.addr() {
                if !self.is_marked(addr) {
                    // SAFETY: clearing dead target to `EMPTY` before sweep frees or unmarks it.
                    unsafe {
                        space::write(slot0, W::EMPTY.bits());
                        if header & WEAK_YOUNG != 0 {
                            space::write(cell, header & !WEAK_YOUNG);
                        }
                    }
                    if header & WEAK_NOTIFY != 0 {
                        cleared.push(cell);
                    }
                }
            }
        }
    }

    /// How many live `notify = true` weak cells have had their targets collected and await draining.
    pub fn pending_cleared_weak(&self) -> usize {
        assert!(!self.collecting.get(), "reading pending cleared weak cells during a collection");
        self.old.borrow().weak.cleared.len()
    }
}

impl<W: Word> Scope<'_, W> {
    /// Allocates an old-space weak cell with slot 0 as the weak target and `extra_slots` strongly traced value slots
    /// (`1..=extra_slots`). All slots start as `W::EMPTY`. When `notify` is true, full collections enqueue this cell
    /// for [`Scope::drain_cleared_weak`] if its target dies while the cell itself remains live.
    pub fn alloc_weak(&self, kind: u16, extra_slots: u32, notify: bool) -> Result<Local<'_>, OutOfMemory> {
        let total = extra_slots.checked_add(1).ok_or(OutOfMemory)?;
        if total > MAX_SLOTS {
            return Err(OutOfMemory);
        }
        let sort = WEAK | if notify { WEAK_NOTIFY } else { 0 };
        let cell = self.alloc_with(kind, total, sort, true)?;
        let addr = self.get(cell).addr().expect("a new weak cell");
        self.heap().old.borrow_mut().weak.cells.push(addr);
        Ok(cell)
    }

    /// Allocates an old-space ephemeron with slot 0 as the weak key and `value_slots` (`>= 1`) dependent value slots
    /// (`1..=value_slots`). Dependent values stay live only while both the ephemeron and its key are live.
    pub fn alloc_ephemeron(&self, kind: u16, value_slots: u32) -> Result<Local<'_>, OutOfMemory> {
        assert!(value_slots >= 1, "an ephemeron needs at least one dependent value slot");
        let total = value_slots.checked_add(1).ok_or(OutOfMemory)?;
        if total > MAX_SLOTS {
            return Err(OutOfMemory);
        }
        self.alloc_with(kind, total, EPHEMERON, true)
    }

    /// Drains and roots all live `notify = true` weak cells whose targets were collected since the last drain.
    pub fn drain_cleared_weak(&self) -> Vec<Local<'_>> {
        self.assert_innermost();
        assert!(!self.heap().collecting.get(), "draining cleared weak cells during a collection");
        let cleared = std::mem::take(&mut self.heap().old.borrow_mut().weak.cleared);
        cleared
            .into_iter()
            .map(|addr| {
                let kind = header_kind(self.heap().header_of(addr));
                self.root(W::pointer(kind, addr))
            })
            .collect()
    }
}
