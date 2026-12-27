//! Persistent handles, host state for native functions, and re-entrant `Scope::run` on `Model` (moving GC).

use sg_bytecode::{assemble, compile};
use sg_vm::model::Model;
use sg_vm::{intrinsic, Args, Attrs, Halt, Local, Persistent, Scope, Store, Vm, Word};
use std::cell::RefCell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;

fn compile_ok(source: &str) -> Rc<sg_bytecode::Function> {
    compile(source, 1 << 20).expect("compile")
}

#[test]
fn persistent_handles_survive_moving_gc_and_reuse_slots() {
    let vm = Vm::new(Model::new(4096, 1)).unwrap();
    let p_obj: Persistent;
    let p_fn: Persistent;
    {
        let cx = vm.scope();
        let obj = cx.object().unwrap();
        let key = cx.key("tag").unwrap();
        let val = cx.string("alive").unwrap();
        cx.define(obj, key, val, Attrs::DATA).unwrap();
        p_obj = cx.pin(obj);

        let f = vm.load(&compile_ok("globalThis.__cb = function (x) { return x + 10; };")).unwrap();
        let _ = cx.run(f).unwrap();
        let func = cx.get_named(cx.at(intrinsic::GLOBAL), "__cb").unwrap();
        p_fn = cx.pin(func);
    }

    // Churn allocations to force many moving collections with no Scope locals alive.
    let churn = vm.load(&compile_ok("var a = []; for (var i = 0; i < 40; i++) a[i] = { n: i, s: 'v' + i }; globalThis.__len = a.length;")).unwrap();
    vm.run(churn).unwrap();
    {
        let cx = vm.scope();
        let len = cx.get_named(cx.at(intrinsic::GLOBAL), "__len").unwrap();
        assert_eq!(cx.peek(len).as_int32(), Some(40));
    }

    {
        let cx = vm.scope();
        let obj = cx.pinned(p_obj).unwrap();
        let tag = cx.get_named(obj, "tag").unwrap();
        assert_eq!(String::from_utf16_lossy(&cx.units(tag)), "alive");

        let func = cx.pinned(p_fn).unwrap();
        let arg = cx.int(32);
        let out = cx.call(func, cx.undefined(), &[arg]).unwrap();
        assert_eq!(cx.peek(out).as_int32(), Some(42));

        // Update pinned handle and verify it survives another collection.
        let replacement = cx.string("updated").unwrap();
        cx.set_pinned(p_obj, replacement);
    }

    vm.run(churn).unwrap();

    {
        let cx = vm.scope();
        let updated = cx.pinned(p_obj).unwrap();
        assert_eq!(String::from_utf16_lossy(&cx.units(updated)), "updated");
        cx.unpin(p_obj);
        // Re-pinning reuses the freed slot.
        let fresh = cx.int(7);
        let reused = cx.pin(fresh);
        assert_eq!(reused, p_obj);
        assert_eq!(cx.peek(cx.pinned(reused).unwrap()).as_int32(), Some(7));
        cx.unpin(reused);
    }

    vm.unpin(p_fn);
    let dead_read = catch_unwind(AssertUnwindSafe(|| {
        let cx = vm.scope();
        let _ = cx.pinned(p_fn);
    }));
    assert!(dead_read.is_err(), "reading an unpinned handle must panic");
}

struct HostState {
    log: RefCell<Vec<String>>,
    reentrant_script: u32,
    returning_script: u32,
    throw_script: u32,
    recurse_script: u32,
}

fn dispatch_native<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    let op = cx.peek(cx.slot(args.callee(), 0)?).as_int32().unwrap_or(-1);
    let state = cx.host_state::<HostState>().expect("host state attached");
    match op {
        1 => {
            let msg = cx.to_string(args.get(0))?;
            state.log.borrow_mut().push(String::from_utf16_lossy(&cx.units(msg)));
            // Keep a local across re-entrant script execution + moving GC.
            let marker = cx.string("outer-ok")?;
            let _ = cx.run(state.reentrant_script)?;
            // Also verify Scope::run roots a non-undefined heap value returned directly by a program.
            let direct = cx.run(state.returning_script)?;
            let a = String::from_utf16_lossy(&cx.units(marker));
            let b = String::from_utf16_lossy(&cx.units(cx.to_string(direct)?));
            cx.string(&format!("{a}:{b}"))
        }
        2 => cx.run(state.throw_script),
        3 => cx.run(state.recurse_script),
        _ => Ok(cx.undefined()),
    }
}

#[test]
fn host_state_and_reentrant_scope_run_work_and_guard_stack_depth() {
    let mut vm = Vm::new(Model::new(4096, 1)).unwrap();
    vm.set_native_stack(128 << 10);
    let reentrant_script = vm.load(&compile_ok("var inner = 'nested-' + (20 + 22);")).unwrap();
    let returning_fn = Rc::new(assemble("function ret near 4\n0: LoadConst r2, k0\n1: Return r2\nk0: \"direct-val\"").unwrap());
    let returning_script = vm.load(&returning_fn).unwrap();
    let throw_script = vm.load(&compile_ok("null.foo;")).unwrap();
    let recurse_script = vm.load(&compile_ok("recurse();")).unwrap();
    vm.set_host_state(HostState {
        log: RefCell::new(Vec::new()),
        reentrant_script,
        returning_script,
        throw_script,
        recurse_script,
    });

    {
        let cx = vm.scope();
        let global = cx.at(intrinsic::GLOBAL);
        for (name, op) in [("writeRun", 1), ("throwRun", 2), ("recurse", 3)] {
            let f = cx.closure(name, 1, dispatch_native::<Model>, false, 1).unwrap();
            cx.set_slot(f, 0, cx.int(op));
            cx.define(global, cx.key(name).unwrap(), f, Attrs::DATA).unwrap();
        }
    }

    let main = vm.load(&compile_ok("globalThis.__out = writeRun('hello') + '|' + inner;")).unwrap();
    vm.run(main).unwrap();
    {
        let cx = vm.scope();
        let out = cx.get_named(cx.at(intrinsic::GLOBAL), "__out").unwrap();
        assert_eq!(String::from_utf16_lossy(&cx.units(out)), "outer-ok:direct-val|nested-42");
    }
    assert_eq!(vm.host_state::<HostState>().unwrap().log.borrow().as_slice(), &["hello"]);

    // Exceptions from re-entrant Scope::run propagate into outer try/catch.
    let caught = vm.load(&compile_ok("globalThis.__got = ''; try { throwRun(); } catch (e) { globalThis.__got = e.name; }")).unwrap();
    vm.run(caught).unwrap();
    {
        let cx = vm.scope();
        let got = cx.get_named(cx.at(intrinsic::GLOBAL), "__got").unwrap();
        assert_eq!(String::from_utf16_lossy(&cx.units(got)), "TypeError");
    }

    // Infinite re-entrant Scope::run hits RangeError cleanly instead of overflowing the native stack.
    let overflow = vm.load(&compile_ok("globalThis.__err = ''; try { recurse(); } catch (e) { globalThis.__err = e.name; }")).unwrap();
    vm.run(overflow).unwrap();
    {
        let cx = vm.scope();
        let err = cx.get_named(cx.at(intrinsic::GLOBAL), "__err").unwrap();
        assert_eq!(String::from_utf16_lossy(&cx.units(err)), "RangeError");
    }
}
