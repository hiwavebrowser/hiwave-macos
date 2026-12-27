//! Verifies `Heap::for_each_live_shape` across nursery, old pages, large objects, dead unmarked nursery objects,
//! and swept old objects (runs under Miri as part of `sg-heap`).

use sg_heap::{Config, Heap, OBJECT};
use sg_value::Value;

const OBJ_A: u16 = OBJECT | 1;
const OBJ_B: u16 = OBJECT | 2;

#[test]
fn for_each_live_shape_visits_only_live_objects_of_matching_kind() {
    let heap = Heap::<Value>::new(Config {
        nursery_bytes: 64 << 10,
        first_old_collection_bytes: 256 << 10,
        ..Config::default()
    });

    let scope = heap.scope();
    // 1. Live nursery object of OBJ_A (shape 11).
    let young_live = scope.alloc(OBJ_A, 2).unwrap();
    scope.set_shape(young_live, 11);

    // 2. Live nursery object of OBJ_B (shape 99 — wrong kind, must be skipped).
    let other_kind = scope.alloc(OBJ_B, 2).unwrap();
    scope.set_shape(other_kind, 99);

    // 3. Large old-space object (> 64 KiB -> > 8192 slots) of OBJ_A (shape 22).
    let large_live = scope.alloc(OBJ_A, 9000).unwrap();
    scope.set_shape(large_live, 22);

    // 4. Old-page object promoted via two scavenges (shape 33), plus a dead old object (shape 44) holding a dead
    //    nursery object (shape 55) that becomes unmarked during `collect()`.
    let old_live = scope.alloc(OBJ_A, 2).unwrap();
    scope.set_shape(old_live, 33);
    {
        let inner = scope.child();
        let old_dead = inner.alloc(OBJ_A, 2).unwrap();
        inner.set_shape(old_dead, 44);
        heap.scavenge();
        heap.scavenge();
        // Now `old_live` and `old_dead` are both in old space. Attach a fresh nursery object (shape 55) to `old_dead`.
        let young_only_via_dead_old = inner.alloc(OBJ_A, 2).unwrap();
        inner.set_shape(young_only_via_dead_old, 55);
        inner.store(old_dead, 0, young_only_via_dead_old);
        // Also allocate a dead large object (shape 66).
        let large_dead = inner.alloc(OBJ_A, 9000).unwrap();
        inner.set_shape(large_dead, 66);
    }

    // Collect: frees `old_dead` (44), `large_dead` (66), and unmarks `young_only_via_dead_old` (55).
    heap.collect();

    // Allocate a fresh live nursery object (shape 77) so all three spaces (nursery, old pages, large) are live.
    let nursery_live = scope.alloc(OBJ_A, 2).unwrap();
    scope.set_shape(nursery_live, 77);

    let mut seen = Vec::new();
    heap.for_each_live_shape(OBJ_A, |shape| seen.push(shape));
    seen.sort_unstable();
    assert_eq!(seen, vec![11, 22, 33, 77]);
}
