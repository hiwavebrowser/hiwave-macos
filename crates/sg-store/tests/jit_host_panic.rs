//! A Rust panic under a host function goes through machine code to whoever called the VM: with its own payload,
//! past every `catch` and `finally` of the page, and never as an abort. Each case runs interpreted and compiled.

use sg_bytecode::compile;
use sg_store::HeapStore;
use sg_vm::{intrinsic, Args, Attrs, Halt, Local, Scope, Store, Vm};
use std::panic::{catch_unwind, panic_any, AssertUnwindSafe};

#[derive(Debug, PartialEq)]
struct Boom(&'static str);

fn boom<'s, S: Store>(_: &'s Scope<'_, S>, _: Args<'s>) -> Result<Local<'s>, Halt> {
    panic_any(Boom("host"))
}

fn vm(jit: bool) -> Vm<HeapStore> {
    let vm = Vm::new(HeapStore::new(1 << 16, 0)).expect("vm");
    vm.set_jit_enabled(jit);
    sg_builtins::install(&vm).expect("builtins");
    {
        let cx = vm.scope();
        let f = cx.function("boom", 0, boom::<HeapStore>).expect("function");
        cx.define(cx.at(intrinsic::GLOBAL), cx.key("boom").expect("key"), f, Attrs::DATA).expect("define");
    }
    vm
}

fn load(vm: &Vm<HeapStore>, source: &str) -> u32 {
    vm.load(&compile(source, 1 << 20).expect("compiles")).expect("verifies")
}

fn payload_of(vm: &Vm<HeapStore>, program: u32) -> Option<Boom> {
    match catch_unwind(AssertUnwindSafe(|| vm.run(program).map(|_| ()))) {
        Ok(end) => {
            assert_eq!(end, Ok(()));
            None
        }
        Err(payload) => Some(*payload.downcast::<Boom>().expect("the panic's own payload")),
    }
}

/// Warms `enter(false)` up, then calls `enter(true)`, which must come to `boom()`.
fn check(name: &str, define_enter: &str) {
    for jit in [false, true] {
        let vm = vm(jit);
        let warm = load(&vm, &format!("{define_enter}\nfor (var n = 0; n < 60; n++) enter(false); print('warm');"));
        assert_eq!(payload_of(&vm, warm), None, "{name}, jit {jit}");
        let hit = load(
            &vm,
            "function outer(b) { try { return enter(b); } catch (e) { print('caught'); } finally { if (b) print('finally'); } }
            for (var n = 0; n < 60; n++) outer(n === 50);
            print('went on');",
        );
        assert_eq!(payload_of(&vm, hit), Some(Boom("host")), "{name}, jit {jit}");
        assert_eq!(vm.output(), ["warm"], "{name}, jit {jit}: the page saw the panic");
    }
}

#[test]
fn a_panic_leaves_each_kind_of_helper_with_its_payload() {
    check("call", "function enter(b) { if (b) boom(); return 1; }");
    check("construct", "function K(b) { if (b) boom(); } function enter(b) { return new K(b); }");
    check(
        "machine code calls machine code, with handlers in between",
        "function leaf(b) { if (b) boom(); return 1; }
        function mid(b) { try { return leaf(b) + 1; } catch (e) { print('mid caught'); } }
        function enter(b) { return mid(b) + 1; }",
    );
    check("operator", "function enter(b) { return { valueOf() { if (b) boom(); return 1; } } * 2; }");
    check("comparison", "function enter(b) { if ({ valueOf() { if (b) boom(); return 1; } } < 2) return 1; return 2; }");
    check("getter", "var o = { get x() { if (this.b) boom(); return 1; } }; function enter(b) { o.b = b; return o.x; }");
    check(
        "getter of a prototype",
        "class P { get x() { if (this.b) boom(); return 1; } } var o = new P; function enter(b) { o.b = b; return o.x; }",
    );
    check(
        "setter of a prototype",
        "class P { set x(v) { if (v) boom(); } } var o = new P; function enter(b) { o.x = b; }",
    );
    check("element", "var p = new Proxy({}, { get(t, k) { if (k === '1') boom(); return 1; } }); function enter(b) { return p[b ? 1 : 0]; }");
    check("element write", "var p = new Proxy({}, { set(t, k, v) { if (v) boom(); return true; } }); function enter(b) { p[0] = b; }");
    check(
        "for-in",
        "function enter(b) { var p = new Proxy({ a: 1 }, { ownKeys() { if (b) boom(); return ['a']; } }); for (var k in p) ; }",
    );
    check(
        "for-of",
        "function enter(b) { var i = 0, it = { [Symbol.iterator]() { return this; }, next() { if (b && i) boom(); return { done: i++ > 2 }; } }; for (var v of it) ; }",
    );
}

/// The library's stack capture runs while machine code looks for the handler of a throw: there the panic has to
/// win over the page's `catch` that was about to run.
#[test]
fn a_panic_while_a_handler_is_looked_up_leaves_too() {
    fn capture<S: Store>(_: &Scope<'_, S>, _: Local<'_>, _: Option<&Args<'_>>) -> Result<(), Halt> {
        panic_any(Boom("capture"))
    }
    for jit in [false, true] {
        let vm = vm(jit);
        vm.set_error_capture(capture::<HeapStore>);
        let program = load(
            &vm,
            "function read(o) { try { return o.x; } catch (e) { print('caught'); } }
            for (var n = 0; n < 60; n++) read({ x: 1 });
            print('warm');
            read(null);",
        );
        assert_eq!(payload_of(&vm, program), Some(Boom("capture")), "jit {jit}");
        assert_eq!(vm.output(), ["warm"], "jit {jit}");
    }
}

/// Nothing of the frames a panic left stays behind to be seen: an error made afterwards has the stack it had
/// before, calls nest as deep, and a runaway recursion still ends in a RangeError.
#[test]
fn the_vm_goes_on_after_a_panic_as_before_it() {
    for jit in [false, true] {
        let vm = vm(jit);
        let warm = load(
            &vm,
            "function leaf(b) { if (b) boom(); return 1; }
            function mid(b) { try { return leaf(b) + 1; } finally { } }
            for (var n = 0; n < 60; n++) mid(false);",
        );
        assert_eq!(payload_of(&vm, warm), None);
        let hit = load(&vm, "for (var n = 0; n < 20; n++) mid(n === 19);");
        let after = load(
            &vm,
            "function where() { return new Error('here').stack; }
            var s = 0; for (var n = 0; n < 100; n++) s += mid(false);
            print(s, where());
            function deep(n) { return n ? deep(n - 1) + 1 : 0; } print(deep(50));
            var stopped; try { (function f() { f(); })(); } catch (e) { stopped = e.name; } print(stopped);",
        );
        // The first run tiers `after` up, and an error's stack does not name every compiled frame: the second is the one
        // to compare with.
        assert_eq!(payload_of(&vm, after), None);
        let first = vm.output().len();
        assert_eq!(payload_of(&vm, after), None);
        let before = vm.output().split_off(first);
        assert!(before[0].starts_with("200 "), "{before:?}");
        assert_eq!(before[1..], ["50", "RangeError"]);
        for _ in 0..10 {
            assert_eq!(payload_of(&vm, hit), Some(Boom("host")), "jit {jit}");
        }
        assert_eq!(payload_of(&vm, after), None);
        assert_eq!(vm.output().split_off(first + before.len()), before, "jit {jit}: the same program answers as before the panics");
    }
}
