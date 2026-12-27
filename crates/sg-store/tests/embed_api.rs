//! Persistent handles, host state, and re-entrant `Scope::run` on `HeapStore` (`sg-heap` stress=1).

use sg_bytecode::compile;
use sg_store::HeapStore;
use sg_vm::{intrinsic, Args, Attrs, Halt, Local, Persistent, Scope, Store, Vm, Word};
use std::cell::Cell;

fn compile_ok(source: &str) -> std::rc::Rc<sg_bytecode::Function> {
    compile(source, 1 << 20).expect("compile")
}

struct Counter {
    calls: Cell<u32>,
    script: u32,
}

fn host_call<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let state = cx.host_state::<Counter>().expect("counter state");
    state.calls.set(state.calls.get() + 1);
    let prefix = cx.to_string(args.get(0))?;
    let _ = cx.run(state.script)?;
    let sum = cx.get_named(cx.at(intrinsic::GLOBAL), "__sum")?;
    let out = format!("{}:{}", String::from_utf16_lossy(&cx.units(prefix)), cx.peek(sum).as_int32().unwrap_or(-1));
    cx.string(&out)
}

#[test]
fn heap_store_persistent_handles_and_reentrant_run_under_stress() {
    let mut vm = Vm::new(HeapStore::new(4096, 1)).unwrap();
    let nested = vm.load(&compile_ok("var z = 0; for (var i = 0; i < 10; i++) z += i; globalThis.__sum = z;")).unwrap();
    vm.set_host_state(Counter { calls: Cell::new(0), script: nested });

    let pinned_fn: Persistent;
    let pinned_obj: Persistent;
    {
        let cx = vm.scope();
        let global = cx.at(intrinsic::GLOBAL);
        let f = cx.function("hostCall", 1, host_call::<HeapStore>).unwrap();
        cx.define(global, cx.key("hostCall").unwrap(), f, Attrs::DATA).unwrap();

        let cb = vm.load(&compile_ok("globalThis.__fn = function (a) { return hostCall(a); };")).unwrap();
        let _ = cx.run(cb).unwrap();
        pinned_fn = cx.pin(cx.get_named(global, "__fn").unwrap());

        let o = cx.object().unwrap();
        cx.define(o, cx.key("k").unwrap(), cx.string("promoted").unwrap(), Attrs::DATA).unwrap();
        pinned_obj = cx.pin(o);
    }

    // Force multiple scavenges + old collections.
    let churn = vm.load(&compile_ok("var s = ''; for (var i = 0; i < 30; i++) s = 'x' + i;")).unwrap();
    vm.run(churn).unwrap();

    {
        let cx = vm.scope();
        let o = cx.pinned(pinned_obj).unwrap();
        let k = cx.get_named(o, "k").unwrap();
        assert_eq!(String::from_utf16_lossy(&cx.units(k)), "promoted");

        let cb = cx.pinned(pinned_fn).unwrap();
        let arg = cx.string("ok").unwrap();
        let res = cx.call(cb, cx.undefined(), &[arg]).unwrap();
        assert_eq!(String::from_utf16_lossy(&cx.units(res)), "ok:45");
    }

    assert_eq!(vm.host_state::<Counter>().unwrap().calls.get(), 1);
    vm.unpin(pinned_fn);
    vm.unpin(pinned_obj);
}
