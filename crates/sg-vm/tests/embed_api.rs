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

fn stub_eval<'s, S: Store>(_cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
    Ok(args.get(0))
}

#[test]
fn annex_b_direct_eval_and_classic_script_hoisting() {
    let mut vm = Vm::new(Model::new(4096, 1)).unwrap();
    vm.set_native_stack(128 << 10);
    {
        let cx = vm.scope();
        let global = cx.at(intrinsic::GLOBAL);
        let eval_fn = cx.function("eval", 1, stub_eval::<Model>).unwrap();
        cx.define(global, cx.key("eval").unwrap(), eval_fn, Attrs::DATA).unwrap();
        cx.keep(sg_vm::kept::EVAL, eval_fn);
    }

    // Sloppy direct eval inside a function (including formal parameter) and at global scope.
    let prog = vm
        .load(&sg_bytecode::compile_script(
            "let keepLex = 10; \
             var r1 = (function (f) { var a; eval('a = f; { function f() { return 5; } }'); return a + ':' + f(); })(123); \
             var r2 = (function () { eval('{ function ef() { return 6; } }'); return ef(); })(); \
             eval('if (true) { function gef() { return 13; } }'); \
             if (true) { function scriptHoist() { return 21; } } \
             globalThis.__res = r1 + '|' + r2 + '|' + gef() + '|' + scriptHoist();",
            4 << 20,
        )
        .unwrap())
        .unwrap();
    vm.run(prog).unwrap();
    {
        let cx = vm.scope();
        let res = cx.get_named(cx.at(intrinsic::GLOBAL), "__res").unwrap();
        assert_eq!(String::from_utf16_lossy(&cx.units(res)), "123:5|6|13|21");
    }

    // Second classic script: Annex B block function does not overwrite existing global `let keepLex`.
    let script2 = vm
        .load(&sg_bytecode::compile_script("{ function keepLex() { return 99; } } globalThis.__lex = keepLex;", 4 << 20).unwrap())
        .unwrap();
    vm.run(script2).unwrap();
    {
        let cx = vm.scope();
        let lex = cx.get_named(cx.at(intrinsic::GLOBAL), "__lex").unwrap();
        assert_eq!(cx.peek(lex).as_int32(), Some(10));
    }

    // Second classic script: `let scriptHoist` collides with non-configurable global var from Annex B script hoisting,
    // while `let gef` succeeds because eval's hoisted binding is configurable.
    let collide = vm.load(&sg_bytecode::compile_script("let scriptHoist = 1;", 4 << 20).unwrap()).unwrap();
    assert!(vm.run(collide).is_err());
    let ok_eval_let = vm.load(&sg_bytecode::compile_script("let gef = 42; globalThis.__gef = gef;", 4 << 20).unwrap()).unwrap();
    vm.run(ok_eval_let).unwrap();
    {
        let cx = vm.scope();
        let gef = cx.get_named(cx.at(intrinsic::GLOBAL), "__gef").unwrap();
        assert_eq!(cx.peek(gef).as_int32(), Some(42));
    }
}

#[test]
fn direct_eval_super_private_new_target_and_strict_errors() {
    let mut vm = Vm::new(Model::new(4096, 1)).unwrap();
    vm.set_native_stack(128 << 10);
    {
        let cx = vm.scope();
        let global = cx.at(intrinsic::GLOBAL);
        let eval_fn = cx.function("eval", 1, stub_eval::<Model>).unwrap();
        cx.define(global, cx.key("eval").unwrap(), eval_fn, Attrs::DATA).unwrap();
        cx.keep(sg_vm::kept::EVAL, eval_fn);
    }

    let source = r#"
        class Base {
            constructor(v) { this.v = v; }
            greet() { return 'base:' + this.v; }
            static tag() { return 'BASE'; }
        }
        class Sub extends Base {
            #secret = 41;
            field = eval('new.target') === undefined && eval('this.#secret') === 41 && eval('super.greet()') === 'base:7';
            static sfield = eval('super.tag()') + ':' + (eval('new.target') === undefined);
            constructor(v) {
                var beforeErr = '';
                try { eval('this'); } catch (e) { beforeErr = e.name; }
                eval('super(v)');
                this.beforeErr = beforeErr;
                this.nt = eval('new.target') === Sub;
                this.priv = eval('this.#secret + 1');
                this.sup = eval('super.greet()');
            }
            readPriv() { return eval('this.#secret'); }
        }
        var s = new Sub(7);
        var errs = '';
        try { (function () { 'use strict'; eval('var eval = 1;'); })(); } catch (e) { errs += e.name + ','; }
        try { eval('super.x'); } catch (e) { errs += e.name + ','; }
        try { eval('super()'); } catch (e) { errs += e.name + ','; }
        try { eval('new.target'); } catch (e) { errs += e.name + ','; }
        try { eval('this.#secret'); } catch (e) { errs += e.name + ','; }
        try { class Bad { x = eval('arguments'); } new Bad(); } catch (e) { errs += e.name; }
        globalThis.__out = s.beforeErr + '|' + s.nt + '|' + s.priv + '|' + s.sup + '|' + s.field + '|' + Sub.sfield + '|' + s.readPriv() + '|' + errs;
    "#;
    let prog = vm.load(&sg_bytecode::compile_script(source, 4 << 20).unwrap()).unwrap();
    vm.run(prog).unwrap();
    let cx = vm.scope();
    let out = cx.get_named(cx.at(intrinsic::GLOBAL), "__out").unwrap();
    assert_eq!(
        String::from_utf16_lossy(&cx.units(out)),
        "ReferenceError|true|42|base:7|true|BASE:true|41|SyntaxError,SyntaxError,SyntaxError,SyntaxError,SyntaxError,SyntaxError"
    );
}

/// Two VMs pin at the same places. A debug build tells a handle of the one from the other's.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "a pinned value of another VM")]
fn a_pinned_value_of_another_vm_is_refused() {
    let (a, b) = (Vm::new(Model::new(4096, 0)).unwrap(), Vm::new(Model::new(4096, 0)).unwrap());
    let (ca, cb) = (a.scope(), b.scope());
    let (of_a, _of_b) = (ca.pin(ca.object().unwrap()), cb.pin(cb.object().unwrap()));
    let _ = cb.pinned(of_a);
}
