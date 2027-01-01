//! Every helper machine code can call hands a panic of its host on: out of [`sg_jit::execute`], with its payload,
//! without an abort, without another helper running after it and without the page's handler being looked up.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use sg_bytecode::Function;
use sg_jit::{compile_function, execute, CallIcSlot, JitArena, JitExit, JitFrame, JitHost, PropIcSlot, EXIT_THROW, IC_ELEM_TYPED};
use sg_value::Value;
use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, panic_any, AssertUnwindSafe};

const BIGINT: u64 = 0xFFFC << 48;

/// Panics in the helper called `at`; the others answer as if all went well and change nothing.
struct Host {
    at: &'static str,
    asked: RefCell<Vec<&'static str>>,
}

impl Host {
    fn go(&self, name: &'static str) -> u32 {
        self.asked.borrow_mut().push(name);
        if name == self.at {
            panic_any(name);
        }
        // For the handler's look-up something has to throw first.
        if self.at == "catch_throw" && name == "exec_op" { EXIT_THROW } else { 0 }
    }
}

#[rustfmt::skip]
impl JitHost for Host {
    fn jit_refuel(&self) -> u32 { self.go("refuel") }
    fn jit_exec_op(&self, _: JitFrame<'_>) -> u32 { self.go("exec_op") }
    fn jit_get_prop_slow(&self, _: JitFrame<'_>, _: u8, _: u8, _: u16, _: u16) -> u32 { self.go("get_prop_slow") }
    fn jit_set_prop_slow(&self, _: JitFrame<'_>, _: u8, _: u16, _: u8, _: u16, _: bool) -> u32 { self.go("set_prop_slow") }
    fn jit_get_elem_slow(&self, _: JitFrame<'_>, _: u8, _: u8, _: u8, _: u16) -> u32 { self.go("get_elem_slow") }
    fn jit_set_elem_slow(&self, _: JitFrame<'_>, _: u8, _: u8, _: u8, _: u16, _: bool) -> u32 { self.go("set_elem_slow") }
    fn jit_load_global(&self, _: JitFrame<'_>, _: u8, _: u16, _: bool) -> u32 { self.go("load_global") }
    fn jit_store_global(&self, _: JitFrame<'_>, _: u16, _: u8, _: bool) -> u32 { self.go("store_global") }
    fn jit_load_env(&self, _: u32, _: u8, _: u8, _: u8, _: u16) { self.go("load_env"); }
    fn jit_store_env(&self, _: u32, _: u8, _: u8, _: u16, _: u8) { self.go("store_env"); }
    fn jit_get_typed_elem(&self, _: u32, _: u8, _: u8, _: u8) -> bool { self.go("get_typed_elem") == 0 }
    fn jit_set_typed_elem(&self, _: u32, _: u8, _: u8, _: u8) -> bool { self.go("set_typed_elem") == 0 }
    fn jit_call_op(&self, _: JitFrame<'_>, _: u8, _: u8, _: u8, _: u16, _: u8) -> u32 { self.go("call_op") }
    fn jit_call_getter(&self, _: JitFrame<'_>, _: u8, _: u8, _: u64) -> u32 { self.go("call_getter") }
    fn jit_call_setter(&self, _: JitFrame<'_>, _: u8, _: u8, _: u64) -> u32 { self.go("call_setter") }
    fn jit_define_prop_slow(&self, _: JitFrame<'_>, _: u8, _: u16, _: u8, _: u16) -> u32 { self.go("define_prop_slow") }
    fn jit_new_object(&self, _: u32, _: u32, _: u8) -> u32 { self.go("new_object") }
    fn jit_new_array(&self, _: u32, _: u32, _: u8) -> u32 { self.go("new_array") }
    fn jit_catch_throw(&self, _: u32, _: u32, _: u32, _: u32) -> u64 { u64::from(self.go("catch_throw")) }
    fn jit_load_const_atom(&self, _: u32, _: u16) -> u64 { self.go("load_const_atom"); BIGINT }
    fn jit_write_barrier(&self, _: u64, _: u32, _: u64) { self.go("write_barrier"); }
    fn jit_truthy(&self, _: u64) -> bool { self.go("truthy") != 0 }
    fn jit_cmp_slow(&self, _: JitFrame<'_>) -> u32 { self.go("cmp_slow") }
    fn jit_for_in_next(&self, _: JitFrame<'_>, _: u8, _: u8) -> u32 { self.go("for_in_next") }
    fn jit_iterator_step(&self, _: JitFrame<'_>, _: u8, _: u8, _: u8) -> u32 { self.go("iterator_step") }
    fn jit_nursery_range(&self) -> (u64, u64) { (0, 0) }
}

/// Runs `func` with 7 units of fuel, 9 loop rounds and registers full of `undefined`; for the write barrier with ones
/// that make its store one of a young object into an old environment, and for an element of a typed array with an
/// object whose shape, 0, the cache has.
fn run(func: &Function, host: &Host, fuel: &mut u32, remaining: &mut u64) -> JitExit {
    let mut arena = JitArena::new();
    let compiled = compile_function(&mut arena, func).expect("compiles to machine code");
    let registers = vec![Cell::new(Value::undefined()); 1024];
    // An environment as the store lays it out: the kind in the header's second half-word, then a word, the outer
    // environment (itself, for any depth) and the slots.
    let environment = [Cell::new(9u64 << 16), Cell::new(0), Cell::new(0), Cell::new(0), Cell::new(0)];
    let old = Value::object(environment.as_ptr().expose_provenance() as u64);
    environment[2].set(old.bits());
    let nursery = (0x1000, 0x2000);
    if host.at == "write_barrier" {
        registers.iter().for_each(|register| register.set(old));
        // The first argument.
        registers[2].set(Value::object(nursery.0));
    }
    let mut cached = PropIcSlot::default();
    if host.at.ends_with("typed_elem") {
        // The arguments.
        registers[2].set(old);
        registers[3].set(Value::int32(0));
        cached.entries[0].kind = IC_ELEM_TYPED;
    }
    let ic = vec![Cell::new(cached); usize::from(func.feedback)];
    let call_ic = vec![Cell::new(CallIcSlot::empty()); usize::from(func.feedback)];
    let (mut refuels, mut calls) = (0, 0);
    execute(
        &compiled, host, &registers, &ic, &call_ic, 0, 0, 0, func.frame_size() as u32, false, fuel, &mut refuels,
        &mut calls, u64::MAX, remaining, nursery, 0, 0, 1,
    )
}

#[test]
fn a_panic_in_any_helper_comes_out_of_execute() {
    // Which function of the program to run: its own code, or the innermost one inside.
    fn innermost(main: &Function) -> &Function {
        main.functions.first().map_or(main, |f| innermost(f))
    }
    // Each program runs twice: as it is, and with a `try` between the marks, where the epilogue looks for a handler.
    let cases: &[(&str, &str)] = &[
        ("refuel", "«for (;;) ;»"),
        ("exec_op", "«throw 1;»"),
        ("get_prop_slow", "«a.b;»"),
        ("set_prop_slow", "«a.b = 1;»"),
        ("get_elem_slow", "«a[0];»"),
        ("set_elem_slow", "«a[0] = 1;»"),
        ("get_typed_elem", "function f(o, k) { «return o[k];» }"),
        ("set_typed_elem", "function f(o, k) { «o[k] = 1;» }"),
        ("load_global", "«a;»"),
        ("store_global", "«a = 1;»"),
        ("load_env", "function f() { var x = 1; return function () { «return x;» }; }"),
        ("store_env", "function f() { var x = 1; return function () { «x = 2;» }; }"),
        ("write_barrier", "function f() { var x = 1; return function (v) { «x = v;» }; }"),
        ("call_op", "«a();»"),
        ("call_op", "«new a();»"),
        ("define_prop_slow", "«a = { b: 1 };»"),
        ("new_object", "«a = {};»"),
        ("new_array", "«a = [];»"),
        ("catch_throw", "«try { throw 1; } catch (e) { a = 1; }»"),
        ("load_const_atom", "«a = 'text';»"),
        ("truthy", "function f(x) { «x = 10n; if (x) return 1;» return 2; }"),
        ("cmp_slow", "function f(x, y) { «if (x < y) return 1;» return 2; }"),
        ("for_in_next", "«for (var k in a) ;»"),
        ("iterator_step", "«for (var k of a) ;»"),
    ];
    for &(at, source) in cases {
        for (open, close) in [("", ""), ("try {", "} catch (seen) { a = 1; }")] {
            let source = source.replace('«', open).replace('»', close);
            let main = sg_bytecode::compile(&source, 1 << 20).expect("compiles");
            let func = innermost(&main);
            let host = Host { at, asked: RefCell::default() };
            let (mut fuel, mut remaining) = (7, 9);
            let end = catch_unwind(AssertUnwindSafe(|| run(func, &host, &mut fuel, &mut remaining)));
            let asked = host.asked.into_inner();
            let payload = match end {
                Ok(exit) => panic!("{at}: {source}: ended with {exit:?} after {asked:?}"),
                Err(payload) => payload,
            };
            assert_eq!(payload.downcast_ref::<&str>(), Some(&at), "{source}: {asked:?}");
            assert_eq!(asked.last(), Some(&at), "{source}: nothing ran after the panic");
            assert_eq!(asked.iter().filter(|&&name| name == at).count(), 1, "{source}: {asked:?}");
            if at == "refuel" {
                // The counts of the frame that was left are the caller's again.
                assert_eq!((fuel, remaining), (4096, 2), "{source}");
            }
        }
    }
}
