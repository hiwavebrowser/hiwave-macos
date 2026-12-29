//! Verifies `typeof` and ASCII single-character string indexing reuse pinned strings without per-call heap allocations.

use sg_bytecode::compile_script;
use sg_store::HeapStore;
use sg_vm::Vm;

#[test]
fn typeof_and_ascii_indexing_allocate_zero_in_steady_state() {
    let store = HeapStore::new(1 << 20, 0);
    let vm = Vm::new(store).unwrap();
    sg_builtins::install(&vm).unwrap();
    let warm = compile_script(
        "function probe(s, x) { \
           var ok = 0; \
           for (var i = 0; i < 500; i++) { \
             if (typeof x === 'string' && typeof s === 'string' && s[0] === 'c') ok++; \
           } \
           return ok; \
         } \
         probe('class', 'val');",
        4 << 20,
    )
    .unwrap();
    let warm_prog = vm.load(&warm).unwrap();
    {
        let cx = vm.scope();
        let out = cx.run(warm_prog).unwrap();
        assert_eq!(cx.to_number(out).unwrap(), 500.0);
    }

    let steady = compile_script("probe('class', 'val');", 4 << 20).unwrap();
    let steady_prog = vm.load(&steady).unwrap();
    let before = vm.scope().store().counters().allocations;
    {
        let cx = vm.scope();
        let out = cx.run(steady_prog).unwrap();
        assert_eq!(cx.to_number(out).unwrap(), 500.0);
    }
    let after = vm.scope().store().counters().allocations;
    assert_eq!(
        after - before,
        0,
        "steady-state typeof + ASCII s[0] loop must allocate 0 heap objects (allocated {})",
        after - before
    );
}

#[test]
fn cached_typeof_and_ascii_strings_survive_gc_stress() {
    let store = HeapStore::new(1 << 20, 1);
    let vm = Vm::new(store).unwrap();
    sg_builtins::install(&vm).unwrap();
    let prog = compile_script(
        "var out = [ \
           typeof undefined, typeof true, typeof 1, typeof 'a', \
           typeof Symbol(), typeof 1n, typeof null, typeof (() => {}), \
           'abc'[0], 'abc'[1], 'abc'[2], 'é'[0] \
         ].join('|'); \
         out;",
        4 << 20,
    )
    .unwrap();
    let loaded = vm.load(&prog).unwrap();
    let cx = vm.scope();
    let out = cx.run(loaded).unwrap();
    assert_eq!(
        String::from_utf16_lossy(&cx.to_units(out).unwrap()),
        "undefined|boolean|number|string|symbol|bigint|object|function|a|b|c|é"
    );
}
