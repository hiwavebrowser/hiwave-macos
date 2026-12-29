//! End-to-end GC tests for real ephemeron/weak-cell collections (`WeakMap`, `WeakSet`, `WeakRef`,
//! `FinalizationRegistry`), host-data objects with safe-point finalizers, and zero-copy Rust `Vec<u8>` bytes on
//! `HeapStore` and `sg-builtins`.

use sg_bytecode::compile;
use sg_store::HeapStore;
use sg_vm::{intrinsic, Attrs, Class, Store, Vm};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn compile_ok(source: &str) -> Rc<sg_bytecode::Function> {
    compile(source, 4 << 20).expect("compile")
}

fn on_big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .name("weak-and-host".into())
        .stack_size(16 << 20)
        .spawn(f)
        .expect("spawn")
        .join()
        .expect("test panicked");
}

struct DropCounter {
    id: u32,
    drops: Arc<AtomicUsize>,
}

impl Drop for DropCounter {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn weak_map_weak_set_weak_ref_and_finalization_registry_reclaim_on_gc() {
    on_big_stack(|| {
    let vm = Vm::new(HeapStore::new(1 << 16, 0)).unwrap();
    sg_builtins::install(&vm).unwrap();

    // 1. WeakMap ephemerons: break k -> v -> k cycle when k dies, preserve k1 -> k2 -> v chain while k1 lives.
    // 2. WeakSet: drops dead objects and stays bounded under churn.
    // 3. WeakRef: KeepDuringJob keeps target alive during the turn, then clears after end_of_turn + collect.
    // 4. FinalizationRegistry: fires cleanup at end_of_turn, respects unregister(token), and skips dead registries.
    let setup = vm
        .load(&compile_ok(
            "globalThis.wm = new WeakMap();\
             globalThis.ws = new WeakSet();\
             globalThis.cleaned = [];\
             globalThis.reg = new FinalizationRegistry(function (held) { cleaned.push(held); });\
             globalThis.deadCleaned = [];\
             (function () {\
               var deadReg = new FinalizationRegistry(function (h) { deadCleaned.push(h); });\
               deadReg.register({}, 'should-not-run');\
             })();\
             var live1 = { name: 'live1' };\
             var live2 = { name: 'live2' };\
             wm.set(live1, live2);\
             wm.set(live2, 'chain-value');\
             ws.add(live1);\
             globalThis.live1 = live1;\
             var tok = {};\
             (function () {\
               var cycKey = { tag: 'cycle' };\
               var cycVal = { back: cycKey };\
               wm.set(cycKey, cycVal);\
               ws.add(cycKey);\
               globalThis.wr = new WeakRef(cycKey);\
               reg.register(cycKey, 'cycle-dead');\
               var unregTarget = {};\
               reg.register(unregTarget, 'unregistered', tok);\
               globalThis.unregResult1 = reg.unregister(tok);\
               globalThis.unregResult2 = reg.unregister(tok);\
             })();\
             globalThis.sameTurnDeref = wr.deref() !== undefined;",
        ))
        .unwrap();
    vm.run(setup).unwrap();

    // Even if we collect during the SAME turn, `WeakRef`'s KeepDuringJob must keep `cycKey` alive!
    vm.collect();
    let check_same_turn = vm.load(&compile_ok("globalThis.stillAliveInTurn = wr.deref() !== undefined;")).unwrap();
    vm.run(check_same_turn).unwrap();

    // End the turn (clears KeepDuringJob), then collect so `cycKey` and `deadReg` die, then end_of_turn runs cleanups.
    vm.end_of_turn().unwrap();
    vm.collect();
    vm.end_of_turn().unwrap();

    // Churn 2,000 temporary keys into WeakMap and WeakSet to ensure dead tombstones compact without growing unboundedly.
    let churn = vm
        .load(&compile_ok(
            "for (var i = 0; i < 2000; i++) {\
               var k = { i: i };\
               wm.set(k, { payload: i });\
               ws.add(k);\
             }\
             globalThis.afterSummary = [\
               sameTurnDeref,\
               stillAliveInTurn,\
               wr.deref() === undefined,\
               wm.get(wm.get(live1)),\
               ws.has(live1),\
               unregResult1,\
               unregResult2,\
               cleaned.join(','),\
               deadCleaned.length\
             ].join('|');",
        ))
        .unwrap();
    vm.run(churn).unwrap();
    vm.collect();
    vm.end_of_turn().unwrap();

    let cx = vm.scope();
    let summary = cx.get_named(cx.at(intrinsic::GLOBAL), "afterSummary").unwrap();
    assert_eq!(
        String::from_utf16_lossy(&cx.units(summary)),
        "true|true|true|chain-value|true|true|false|cycle-dead|0"
    );
    });
}

#[test]
fn host_data_objects_and_zero_copy_bytes_work_through_vm_and_store() {
    let vm = Vm::new(HeapStore::new(1 << 16, 0)).unwrap();
    sg_builtins::install(&vm).unwrap();

    let drops = Arc::new(AtomicUsize::new(0));
    {
        let cx = vm.scope();
        let proto = cx.at(intrinsic::OBJECT_PROTO);
        let kept = cx
            .alloc_host(proto, Class::Ordinary, 0, Box::new(DropCounter { id: 42, drops: drops.clone() }))
            .unwrap();
        let doomed = cx
            .alloc_host(proto, Class::Ordinary, 0, Box::new(DropCounter { id: 99, drops: drops.clone() }))
            .unwrap();
        let taken = cx
            .alloc_host(proto, Class::Ordinary, 0, Box::new(DropCounter { id: 7, drops: drops.clone() }))
            .unwrap();

        assert_eq!(cx.with_host_data(kept, |d| d.downcast_ref::<DropCounter>().unwrap().id), Some(42));
        assert_eq!(cx.with_host_data(doomed, |d| d.downcast_ref::<DropCounter>().unwrap().id), Some(99));

        // Detaching payload drops it immediately when dropped by caller, without queueing a second finalizer.
        let detached = cx.take_host_data(taken).unwrap();
        assert_eq!(detached.downcast_ref::<DropCounter>().unwrap().id, 7);
        drop(detached);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        assert!(cx.with_host_data(taken, |_| ()).is_none());

        // Root `kept` on globalThis; leave `doomed` unrooted once scope exits.
        let global = cx.at(intrinsic::GLOBAL);
        cx.define(global, cx.key("domNode").unwrap(), kept, Attrs::DATA).unwrap();

        // Zero-copy Vec<u8> takeover into external bytes.
        let buf = vec![0xDEu8, 0xAD, 0xBE, 0xEF, 0x11, 0x22, 0x33, 0x44];
        let bytes = cx.take_bytes(buf).unwrap();
        assert_eq!(vm.store.read_bytes::<4>(cx.peek(bytes), 0), Some([0xDE, 0xAD, 0xBE, 0xEF]));
        assert_eq!(vm.store.read_bytes::<4>(cx.peek(bytes), 4), Some([0x11, 0x22, 0x33, 0x44]));
        assert_eq!(vm.store.bytes_info(cx.peek(bytes)).length, 8);
    }

    // Collect: `doomed` is queued in pending_finalizers, NOT dropped inside GC.
    vm.collect();
    assert_eq!(vm.pending_finalizers(), 1);
    assert_eq!(drops.load(Ordering::SeqCst), 1);

    // Safe-point release drops `doomed` cleanly.
    assert_eq!(vm.release_finalized(), 1);
    assert_eq!(vm.pending_finalizers(), 0);
    assert_eq!(drops.load(Ordering::SeqCst), 2);

    // `domNode` (`kept`) is still live and its payload is intact.
    {
        let cx = vm.scope();
        let node = cx.get_named(cx.at(intrinsic::GLOBAL), "domNode").unwrap();
        assert_eq!(cx.with_host_data(node, |d| d.downcast_ref::<DropCounter>().unwrap().id), Some(42));
    }
}
