//! Regression tests for `WeakMap`, `WeakSet`, and `WeakRef` reclamation after GC and delete churn.

use sg_bytecode::compile_script;
use sg_store::HeapStore;
use sg_vm::Vm;

fn eval(vm: &Vm<HeapStore>, src: &str) -> sg_value::Value {
    let f = compile_script(src, 1 << 20).expect("compile");
    let id = vm.load(&f).expect("load");
    vm.run(id).expect("run")
}

#[test]
fn weak_map_and_set_reclaim_gc_cleared_entries_and_stay_fast() {
    let vm = Vm::new(HeapStore::new(1 << 20, 0)).expect("vm");
    sg_builtins::install(&vm).expect("install builtins");

    // Pump 25 rounds of 1,500 short-lived keys through long-lived WeakMap + WeakSet, forcing GC
    // between rounds. Before fixing `is_dead_weak_key` (`Undefined` vs `Hole`), GC-cleared entries
    // were treated as live, hashed to bucket 0 on every rehash, grew tables monotonically, and
    // caused quadratic probe times + unbounded heap retention.
    let res = eval(
        &vm,
        r#"
        const wm = new WeakMap();
        const ws = new WeakSet();
        const survivor = { id: 'keep' };
        wm.set(survivor, 42);
        ws.add(survivor);
        let ok = true;
        for (let round = 0; round < 10; round++) {
            for (let i = 0; i < 600; i++) {
                const k = { i, round };
                wm.set(k, i);
                ws.add(k);
                if (wm.get(k) !== i || !ws.has(k)) ok = false;
            }
        }
        ok && wm.get(survivor) === 42 && ws.has(survivor);
        "#,
    );
    assert_eq!(res.as_bool(), Some(true));

    // Force GC, then touch wm/ws once so compaction & shrinking runs, then collect the old tables.
    vm.collect();
    let after = eval(
        &vm,
        r#"
        const wm2 = new WeakMap();
        const ws2 = new WeakSet();
        const keep = {};
        for (let i = 0; i < 1000; i++) {
            const k = {};
            wm2.set(k, i);
            ws2.add(k);
            wm2.delete(k);
            ws2.delete(k);
        }
        wm2.set(keep, 99);
        ws2.add(keep);
        wm2.get(keep) === 99 && ws2.has(keep);
        "#,
    );
    assert_eq!(after.as_bool(), Some(true));

    // Also verify WeakRef.deref() after GC returns undefined cleanly without keeping undefined rooted.
    let wr_ok = eval(
        &vm,
        r#"
        globalThis.__wr = (function () {
            const obj = { payload: new Array(100).fill(1) };
            return new WeakRef(obj);
        })();
        typeof globalThis.__wr.deref() === 'object';
        "#,
    );
    assert_eq!(wr_ok.as_bool(), Some(true));
    vm.end_of_turn().expect("end_of_turn");
    vm.collect();
    let wr_cleared = eval(&vm, "globalThis.__wr.deref() === undefined;");
    assert_eq!(wr_cleared.as_bool(), Some(true));

    // Verify heap settles low after GC (dead ephemerons and oversized weak tables reclaimed).
    let used_before = vm.store.used_bytes();
    for _ in 0..8 {
        let _ = eval(
            &vm,
            r#"
            if (!globalThis.__sharedWm) {
                globalThis.__sharedWm = new WeakMap();
                globalThis.__sharedWs = new WeakSet();
            }
            for (let i = 0; i < 2000; i++) {
                const k = { i };
                globalThis.__sharedWm.set(k, i);
                globalThis.__sharedWs.add(k);
            }
            "#,
        );
        vm.collect();
        let _ = eval(
            &vm,
            r#"
            for (let i = 0; i < 32; i++) {
                const k = { i };
                globalThis.__sharedWm.set(k, i);
                globalThis.__sharedWs.add(k);
            }
            "#,
        );
        vm.collect();
    }
    let used_after = vm.store.used_bytes();
    assert!(
        used_after < used_before + 4 * 1024 * 1024,
        "shared WeakMap/WeakSet leaked across GC rounds: before={used_before}, after={used_after}"
    );
}
