//! Weak cells and ephemerons: young and old clearing, notification without resurrection, ephemeron chains,
//! nested ephemerons, cycle breaking, and stress-1 / Miri safety.

mod common;

use common::{int, NONE, W};
use sg_heap::{Config, Heap};
use std::cell::Cell;
use std::rc::Rc;

const KIND: u16 = 11;

struct Tracked(Rc<Cell<u32>>);

impl Drop for Tracked {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

#[test]
fn weak_cell_clears_dead_young_and_old_targets_and_traces_extra_slots() {
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, stress: u32::MAX, ..Config::default() });
    let scope = heap.scope();
    let cell = scope.alloc_weak(KIND, 2, false).unwrap();
    let extra = scope.alloc(KIND, 1).unwrap();
    scope.store_immediate(extra, 0, int(77));
    scope.store(cell, 1, extra);
    scope.store_immediate(cell, 2, int(88));

    // Young target survives scavenge while rooted, then clears immediately when unrooted.
    {
        let inner = scope.child();
        let target = inner.alloc(KIND, 1).unwrap();
        inner.store_immediate(target, 0, int(11));
        inner.store(cell, 0, target);
        heap.scavenge();
        assert_eq!(inner.peek(inner.load(cell, 0), 0), int(11));
    }
    heap.scavenge();
    assert_eq!(scope.peek(cell, 0), NONE, "dead young target must clear on scavenge");
    assert_eq!(scope.peek(scope.load(cell, 1), 0), int(77), "strong extra slot must stay live");
    assert_eq!(scope.peek(cell, 2), int(88));

    // Old target survives promotion + collect while rooted, then clears on collect when unrooted.
    {
        let inner = scope.child();
        let target = inner.alloc(KIND, 1).unwrap();
        inner.store_immediate(target, 0, int(22));
        inner.store(cell, 0, target);
        heap.scavenge();
        heap.scavenge(); // promote target to old space
        heap.collect();
        assert_eq!(inner.peek(inner.load(cell, 0), 0), int(22));
    }
    heap.collect();
    assert_eq!(scope.peek(cell, 0), NONE, "dead old target must clear on collect");
    assert_eq!(scope.peek(scope.load(cell, 1), 0), int(77));
    assert_eq!(heap.pending_cleared_weak(), 0, "notify=false cells never queue notifications");
}

#[test]
fn weak_cell_notifications_fire_once_when_live_and_never_resurrect_dead_cells() {
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, stress: u32::MAX, ..Config::default() });
    let scope = heap.scope();

    let live_young = scope.alloc_weak(KIND, 1, true).unwrap();
    scope.store_immediate(live_young, 1, int(1));
    let live_old = scope.alloc_weak(KIND, 1, true).unwrap();
    scope.store_immediate(live_old, 1, int(2));
    let unregistered = scope.alloc_weak(KIND, 1, true).unwrap();
    scope.store_immediate(unregistered, 1, int(3));

    {
        let inner = scope.child();
        let t_young = inner.alloc(KIND, 0).unwrap();
        let t_unreg = inner.alloc(KIND, 0).unwrap();
        inner.store(live_young, 0, t_young);
        inner.store(unregistered, 0, t_unreg);

        // Dead notify=true cell with a dead young target must never notify or resurrect.
        let dead_cell = inner.alloc_weak(KIND, 1, true).unwrap();
        inner.store_immediate(dead_cell, 1, int(99));
        let t_dead_cell = inner.alloc(KIND, 0).unwrap();
        inner.store(dead_cell, 0, t_dead_cell);
    }
    // Scavenge clears young targets; notification waits for collect() to confirm cell liveness.
    heap.scavenge();
    assert_eq!(scope.peek(live_young, 0), NONE);
    assert_eq!(heap.pending_cleared_weak(), 0);

    // Overwriting slot 0 before collect() cancels a pending young-clear notification (e.g. unregister).
    scope.store_immediate(unregistered, 0, NONE);

    // Attach an old target to `live_old`, then let it die.
    {
        let inner = scope.child();
        let t_old = inner.alloc(KIND, 0).unwrap();
        inner.store(live_old, 0, t_old);
        heap.scavenge();
        heap.scavenge();
    }

    heap.collect();
    assert_eq!(heap.pending_cleared_weak(), 2);
    let drained = scope.drain_cleared_weak();
    assert_eq!(drained.len(), 2);
    let mut ids: Vec<W> = drained.iter().map(|&c| scope.peek(c, 1)).collect();
    ids.sort_by_key(|w| w.bits());
    assert_eq!(ids, vec![int(1), int(2)]);

    // Second collect does not re-notify already-cleared cells.
    heap.collect();
    assert_eq!(heap.pending_cleared_weak(), 0);
}

#[test]
fn ephemeron_chains_nested_ephemerons_and_cycle_breaking_work_in_both_spaces() {
    for promote in [false, true] {
        let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, stress: u32::MAX, ..Config::default() });
        let drops = Rc::new(Cell::new(0));
        let scope = heap.scope();

        // Chain: k1 -> k2 -> k3 -> host_val, plus nested ephemeron reached only through e1's value.
        let e1 = scope.alloc_ephemeron(KIND, 1).unwrap();
        let e2 = scope.alloc_ephemeron(KIND, 1).unwrap();
        let e_cycle = scope.alloc_ephemeron(KIND, 1).unwrap();

        let holder = scope.alloc(KIND, 1).unwrap();
        {
            let inner = scope.child();
            let k1 = inner.alloc(KIND, 1).unwrap();
            let k2 = inner.alloc(KIND, 1).unwrap();
            let k3 = inner.alloc(KIND, 1).unwrap();
            let nested_eph = inner.alloc_ephemeron(KIND, 1).unwrap();
            let host_val = inner.alloc_host(KIND, 1, Box::new(Tracked(Rc::clone(&drops)))).unwrap();
            inner.store_immediate(host_val, 0, int(555));

            // e1: k1 -> pair(k2, nested_eph)
            let pair = inner.alloc(KIND, 2).unwrap();
            inner.store(pair, 0, k2);
            inner.store(pair, 1, nested_eph);
            inner.store(e1, 0, k1);
            inner.store(e1, 1, pair);

            // e2: k2 -> k3
            inner.store(e2, 0, k2);
            inner.store(e2, 1, k3);

            // nested_eph (only reachable via e1's value!): k3 -> host_val
            inner.store(nested_eph, 0, k3);
            inner.store(nested_eph, 1, host_val);

            // Keep only k1 rooted via `holder`.
            inner.store(holder, 0, k1);

            // Cycle: cycle_key <- cycle_val, with e_cycle: cycle_key -> cycle_val (no external root!).
            let cycle_key = inner.alloc(KIND, 0).unwrap();
            let cycle_val = inner.alloc_host(KIND, 1, Box::new(Tracked(Rc::clone(&drops)))).unwrap();
            inner.store(cycle_val, 0, cycle_key);
            inner.store(e_cycle, 0, cycle_key);
            inner.store(e_cycle, 1, cycle_val);

            if promote {
                heap.scavenge();
                heap.scavenge();
            }
        }

        // Collect: k1 is live, so k2, nested_eph, k3, and host_val MUST stay live; cycle_key & cycle_val MUST die!
        heap.collect();
        assert_eq!(heap.release_finalized(), 1, "cycle value must be collected (promote={promote})");
        assert_eq!(drops.get(), 1);
        assert_eq!(scope.peek(e_cycle, 0), NONE);
        assert_eq!(scope.peek(e_cycle, 1), NONE);

        {
            let check = scope.child();
            let pair = check.load(e1, 1);
            let nested_eph = check.load(pair, 1);
            let host_val = check.load(nested_eph, 1);
            assert_eq!(check.peek(host_val, 0), int(555), "ephemeron chain + nested value must survive");
        }

        // Now drop k1: the entire chain (k1, pair, k2, nested_eph, k3, host_val) must be collected!
        scope.store_immediate(holder, 0, NONE);
        heap.collect();
        assert_eq!(heap.release_finalized(), 1, "dropping root key must release chain value (promote={promote})");
        assert_eq!(drops.get(), 2);
        assert_eq!(scope.peek(e1, 0), NONE);
        assert_eq!(scope.peek(e1, 1), NONE);
        assert_eq!(scope.peek(e2, 0), NONE);
        assert_eq!(scope.peek(e2, 1), NONE);
    }
}

#[test]
fn dead_ephemeron_releases_value_even_when_key_stays_live_and_stress1_passes() {
    let heap: Heap<W> = Heap::new(Config { nursery_bytes: 4096, stress: 1, ..Config::default() });
    let drops = Rc::new(Cell::new(0));
    let scope = heap.scope();
    let live_key = scope.alloc(KIND, 1).unwrap();
    scope.store_immediate(live_key, 0, int(123));

    {
        let inner = scope.child();
        let dead_eph = inner.alloc_ephemeron(KIND, 1).unwrap();
        let val = inner.alloc_host(KIND, 0, Box::new(Tracked(Rc::clone(&drops)))).unwrap();
        inner.store(dead_eph, 0, live_key);
        inner.store(dead_eph, 1, val);
    }

    // Churn under stress=1 to trigger repeated scavenges + full collects.
    for i in 0..8 {
        let tmp = scope.alloc(KIND, 2).unwrap();
        scope.store_immediate(tmp, 0, int(i));
    }
    heap.collect();
    assert_eq!(heap.release_finalized(), 1, "dead ephemeron must not keep value alive even for a live key");
    assert_eq!(drops.get(), 1);
    assert_eq!(scope.peek(live_key, 0), int(123));
}
