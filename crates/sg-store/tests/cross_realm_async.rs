//! Regression tests for cross-realm `async`/`await`, `async function*`, and `function*` resumption
//! (Speedometer 3.1 `Perf-Dashboard` iframe stall).

use sg_bytecode::compile;
use sg_store::HeapStore;
use sg_vm::Vm;

#[test]
fn cross_realm_async_await_and_generators_resume_in_their_own_realm() {
    let vm = Vm::new(HeapStore::new(1 << 20, 0)).expect("vm");
    sg_builtins::install(&vm).expect("main builtins");

    let child_realm = vm.new_realm().expect("child realm");
    vm.with_realm(child_realm, || {
        sg_builtins::install(&vm).expect("child builtins");
    });

    // Define child-realm globals/lexicals and start an async function, an async generator,
    // and a sync generator inside `child_realm`.
    let child_src = r#"
        const childConst = "from-child";
        var childLog = [];
        var p = (async function () {
            childLog.push("a1:" + childConst);
            var v = await Promise.resolve(42);
            childLog.push("a2:" + childConst + ":" + v);
            return childConst + ":" + v;
        })();
        var ag = (async function* () {
            var x = await Promise.resolve(7);
            yield childConst + ":" + x;
        })();
        var agNext = ag.next();
        var g = (function* () {
            yield "g1:" + childConst;
            yield "g2:" + childConst;
        })();
        g.next();
        p.then(function (v) { childLog.push("p:" + v); });
        agNext.then(function (r) { childLog.push("ag:" + r.value); });
    "#;
    let child_prog = vm.load(&compile(child_src, 1 << 20).expect("compile")).expect("load");
    vm.with_realm(child_realm, || {
        vm.run(child_prog).expect("child script runs");
    });

    // Drain promise microtasks while the MAIN realm is active (as the browser host does).
    // Before the RealmGuard fix in `resume_async` / `async_gen_step`, these threw
    // `ReferenceError: childConst is not defined` because they resumed in the main realm.
    vm.run_jobs().expect("jobs drain cleanly from main realm");

    // Resume the child generator while the MAIN realm is active.
    {
        let cx = vm.scope();
        let child_global = cx.realm_global(child_realm).expect("child global");
        let g = cx.get_named(child_global, "g").expect("g");
        let next_fn = cx.get_named(g, "next").expect("next");
        let step = cx.call(next_fn, g, &[]).expect("cross-realm generator.next");
        let val = cx.get_named(step, "value").expect("value");
        let s = cx.to_string(val).expect("str");
        assert_eq!(String::from_utf16_lossy(&cx.units(s)), "g2:from-child");
    }

    let read = vm.load(&compile("print(childLog.join('|'));", 1 << 20).expect("compile")).expect("load");
    vm.with_realm(child_realm, || {
        vm.run(read).expect("read");
    });
    assert_eq!(
        vm.output(),
        vec!["a1:from-child|a2:from-child:42|p:from-child:42|ag:from-child:7"]
    );
}
