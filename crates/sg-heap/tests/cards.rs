//! Card table for large old-space objects: verifies that a small collection scans only dirty cards (64 slots each),
//! clears cards once targets promote or are overwritten, handles promoted medium objects (`> 64` slots), cleans dead
//! large objects on full collection, and passes under `stress = 1` and Miri.

mod common;

use common::{int, NONE, W};
use sg_heap::{Config, Heap};

const KIND: u16 = 12;

#[test]
fn large_old_object_with_one_young_slot_scans_only_one_card() {
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 8192, stress: u32::MAX, ..Config::default() });
    let scope = heap.scope();
    // 16,384 slots = 128 KiB (> LARGE_BYTES), allocated directly in old space (256 cards of 64 slots).
    let big = scope.alloc(KIND, 16_384).unwrap();
    {
        let inner = scope.child();
        let young = inner.alloc(KIND, 1).unwrap();
        inner.store_immediate(young, 0, int(9001));
        inner.store(big, 10_000, young);
    }

    let before = heap.remembered_slots_scanned();
    heap.scavenge();
    let first_scan = heap.remembered_slots_scanned() - before;
    assert_eq!(first_scan, 64, "must scan only the single dirty 64-slot card, not all 16,384 slots");
    assert_eq!(scope.peek(scope.load(big, 10_000), 0), int(9001));

    // Second scavenge promotes `young` to old space and clears the card.
    let before2 = heap.remembered_slots_scanned();
    heap.scavenge();
    assert_eq!(heap.remembered_slots_scanned() - before2, 64);
    assert_eq!(scope.peek(scope.load(big, 10_000), 0), int(9001));

    // Third scavenge: card was cleared, so zero slots are scanned!
    let before3 = heap.remembered_slots_scanned();
    heap.scavenge();
    assert_eq!(heap.remembered_slots_scanned() - before3, 0, "clean card must not be rescanned");
    assert_eq!(scope.peek(scope.load(big, 10_000), 0), int(9001));
}

#[test]
fn multiple_dirty_cards_across_word_boundaries_and_promoted_medium_objects() {
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 16_384, stress: u32::MAX, ..Config::default() });
    let scope = heap.scope();

    // 9,000 slots spans > 128 cards (> 2 u64 words in the card bitset).
    let huge = scope.alloc(KIND, 9_000).unwrap();
    let targets = [0u32, 63, 64, 4095, 4096, 8999];
    {
        let inner = scope.child();
        for (i, &slot) in targets.iter().enumerate() {
            let y = inner.alloc(KIND, 1).unwrap();
            inner.store_immediate(y, 0, int(100 + i as i32));
            inner.store(huge, slot, y);
        }
    }
    let before = heap.remembered_slots_scanned();
    heap.scavenge();
    // Cards touched: 0 (slots 0..64), 1 (64..128), 63 (4032..4096), 64 (4096..4160), 140 (8960..9000 -> 40 slots).
    assert_eq!(heap.remembered_slots_scanned() - before, 64 * 4 + 40);
    for (i, &slot) in targets.iter().enumerate() {
        let v = scope.load(huge, slot);
        assert_eq!(scope.peek(v, 0), int(100 + i as i32));
    }

    // Overwriting all slots with immediates clears cards after one scavenge.
    for &slot in &targets {
        scope.store_immediate(huge, slot, NONE);
    }
    heap.scavenge();
    let before_clean = heap.remembered_slots_scanned();
    heap.scavenge();
    assert_eq!(heap.remembered_slots_scanned() - before_clean, 0);

    // Promoted nursery object with 200 slots (> 64, < LARGE_BYTES) holding one young object in card 2 (slot 150).
    let med = scope.alloc(KIND, 200).unwrap();
    heap.scavenge(); // med is now AGED in nursery
    {
        let inner = scope.child();
        let fresh = inner.alloc(KIND, 1).unwrap();
        inner.store_immediate(fresh, 0, int(777));
        inner.store(med, 150, fresh);
    }
    heap.scavenge(); // med promotes to old space with fresh still young in card 2!
    let before_med = heap.remembered_slots_scanned();
    heap.scavenge(); // must scan only card 2 (64 slots), not all 200 slots!
    assert_eq!(heap.remembered_slots_scanned() - before_med, 64);
    assert_eq!(scope.peek(scope.load(med, 150), 0), int(777));
}

#[test]
fn dead_card_marked_objects_and_stress1_work_cleanly() {
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 8192, stress: 1, ..Config::default() });
    let scope = heap.scope();
    {
        let inner = scope.child();
        let big = inner.alloc(KIND, 10_000).unwrap();
        let y = inner.alloc(KIND, 1).unwrap();
        inner.store_immediate(y, 0, int(55));
        inner.store(big, 5_000, y);
        assert_eq!(inner.peek(inner.load(big, 5_000), 0), int(55));
    }
    // Full collection sweeps the dead large object and its card bitset without touching freed memory.
    heap.collect();
    let live = scope.alloc(KIND, 10_000).unwrap();
    let y2 = scope.alloc(KIND, 1).unwrap();
    scope.store_immediate(y2, 0, int(66));
    scope.store(live, 9_999, y2);
    heap.collect();
    assert_eq!(scope.peek(scope.load(live, 9_999), 0), int(66));
}
