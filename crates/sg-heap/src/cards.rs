//! Card table for large old-space objects: avoids scanning an entire large old object (such as a big array or table)
//! during a young-generation scavenge when only a few slots hold nursery pointers.
//!
//! Each card covers [`CARD_SLOTS`] consecutive value slots (512 bytes). Objects with at most [`CARD_SLOTS`] value
//! slots continue using the single-bit `REMEMBERED` set; larger old objects use a per-object dirty-card bitset stored
//! in [`Cards`] and marked by the `CARDS` header bit.

use crate::{space, value_slots, Scavenge, Word, CARDS, HEADER_WORDS, MARKED, WEAK};
use std::collections::BTreeMap;

/// Value slots covered by one card (64 slots = 512 bytes).
pub(crate) const CARD_SLOTS: usize = 64;

/// Dirty-card bitsets for large old-space objects (`value_slots > CARD_SLOTS`).
#[derive(Default)]
pub(crate) struct Cards {
    bits: BTreeMap<u64, Vec<u64>>,
}

impl Cards {
    /// Marks the card covering `slot` of `object` (which has `total_slots` value slots) dirty.
    pub(crate) fn mark(&mut self, object: u64, total_slots: usize, slot: usize) {
        let num_cards = total_slots.div_ceil(CARD_SLOTS);
        let words = num_cards.div_ceil(64);
        let entry = self.bits.entry(object).or_insert_with(|| vec![0u64; words]);
        let card = slot / CARD_SLOTS;
        entry[card / 64] |= 1u64 << (card % 64);
    }

    /// Temporarily takes the whole map out of `OldSpace` for `scavenge()` so `forward()` can borrow `OldSpace` freely.
    pub(crate) fn take_all(&mut self) -> BTreeMap<u64, Vec<u64>> {
        std::mem::take(&mut self.bits)
    }

    pub(crate) fn restore(&mut self, bits: BTreeMap<u64, Vec<u64>>) {
        self.bits = bits;
    }

    /// Drops dead objects' card bitsets before `OldSpace::sweep` clears marks.
    pub(crate) fn sweep(&mut self) {
        self.bits.retain(|&owner, _| {
            // SAFETY: every key in `bits` is an old-space object whose header is intact until `sweep` clears marks.
            unsafe { space::read(owner) & MARKED != 0 }
        });
    }
}

/// Scans only the dirty cards of `object`, forwarding nursery pointers in those cards, clearing cards that no longer
/// hold nursery pointers, and returning whether any dirty card remains.
pub(crate) fn scan_dirty_cards<W: Word>(
    pass: &mut Scavenge<'_, W>,
    cards: &mut BTreeMap<u64, Vec<u64>>,
    object: u64,
) -> bool {
    // SAFETY: `object` is a live old-space object in `remembered_cards`.
    let header = unsafe { space::read(object) };
    let slots = value_slots(header);
    let first = if header & WEAK != 0 { 1 } else { 0 };
    let Some(mut bitset) = cards.remove(&object) else {
        // SAFETY: `object` is live in old space.
        unsafe { space::write(object, header & !CARDS) };
        return false;
    };
    let mut any_dirty = false;
    for (word_idx, word) in bitset.iter_mut().enumerate() {
        let mut dirty = *word;
        if dirty == 0 {
            continue;
        }
        let mut next_dirty = 0u64;
        while dirty != 0 {
            let bit = dirty.trailing_zeros() as usize;
            dirty &= dirty - 1;
            let card = word_idx * 64 + bit;
            let start = (card * CARD_SLOTS).max(first);
            let end = ((card + 1) * CARD_SLOTS).min(slots);
            let mut card_young = false;
            for i in start..end {
                let addr = object + (HEADER_WORDS + i) as u64 * 8;
                // SAFETY: `i < slots`, so `addr` is a valid value slot of `object`.
                let value = pass.forward(W::from_bits(unsafe { space::read(addr) }));
                // SAFETY: `forward` never moves old-space `object`.
                unsafe { space::write(addr, value.bits()) };
                card_young |= value.addr().is_some_and(|a| pass.to.contains(a));
            }
            pass.remembered_slots_scanned += end.saturating_sub(start) as u64;
            if card_young {
                next_dirty |= 1u64 << bit;
                any_dirty = true;
            }
        }
        *word = next_dirty;
    }
    if any_dirty {
        cards.insert(object, bitset);
    } else {
        // SAFETY: `object` is live in old space; re-read header to preserve any other bits.
        unsafe { space::write(object, space::read(object) & !CARDS) };
    }
    any_dirty
}

/// Scans a freshly promoted old-space object: uses dirty cards when `slots > CARD_SLOTS` and `REMEMBERED` otherwise.
pub(crate) fn scan_promoted<W: Word>(
    pass: &mut Scavenge<'_, W>,
    cards: &mut BTreeMap<u64, Vec<u64>>,
    remembered: &mut Vec<u64>,
    remembered_cards: &mut Vec<u64>,
    object: u64,
) {
    // SAFETY: `object` was just promoted to old space and starts with its header.
    let header = unsafe { space::read(object) };
    let slots = value_slots(header);
    if slots <= CARD_SLOTS {
        if pass.scan_old(object) {
            remembered.push(object);
        }
        return;
    }
    let first = if header & WEAK != 0 { 1 } else { 0 };
    let num_cards = slots.div_ceil(CARD_SLOTS);
    let mut bitset = vec![0u64; num_cards.div_ceil(64)];
    let mut any_dirty = false;
    for i in first..slots {
        let addr = object + (HEADER_WORDS + i) as u64 * 8;
        // SAFETY: `i < slots`, so `addr` is a valid value slot of `object`.
        let value = pass.forward(W::from_bits(unsafe { space::read(addr) }));
        // SAFETY: `forward` never moves old-space `object`.
        unsafe { space::write(addr, value.bits()) };
        if value.addr().is_some_and(|a| pass.to.contains(a)) {
            let card = i / CARD_SLOTS;
            bitset[card / 64] |= 1u64 << (card % 64);
            any_dirty = true;
        }
    }
    if any_dirty {
        cards.insert(object, bitset);
        // SAFETY: `object` is live in old space.
        unsafe { space::write(object, (space::read(object) & !crate::REMEMBERED) | CARDS) };
        remembered_cards.push(object);
    }
}
