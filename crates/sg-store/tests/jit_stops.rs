//! A run that ends or cannot be compiled does what the interpreter does.

use sg_store::HeapStore;
use sg_vm::{Halt, Vm};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

fn vm(jit: bool) -> Vm<HeapStore> {
    let vm = Vm::new(HeapStore::new(1 << 16, 0)).expect("vm");
    vm.set_jit_enabled(jit);
    sg_builtins::install(&vm).expect("builtins");
    vm
}

fn run(vm: &Vm<HeapStore>, source: &str) -> Result<(), Halt> {
    let main = sg_bytecode::compile(source, 1 << 20).expect("program compiles");
    vm.run(vm.load(&main).expect("verifies")).map(|_| ())
}

/// What the VM does not do stops the run where it is: nothing before it is done again.
#[test]
fn a_stop_in_compiled_code_does_nothing_twice() {
    // This VM stops at the `message` of an error whose text it does not know.
    for (name, reads) in [
        ("a property", "return e.message;"),
        ("in a call of its own", "return [e].map(function (e) { return e.message; });"),
        ("a comparison", "if (n && { valueOf() { return e.message; } } < 1) return 1;"),
        ("an operator", "return -{ valueOf() { return e.message; } };"),
        ("an iterator", "for (var x of { [Symbol.iterator]() { return { next() { return { done: e.message !== 1 }; } }; } }) ;"),
        ("a comparison, caught", "try { if (n && { valueOf() { return e.message; } } < 1) return 1; } catch (x) { n += 100; } finally { n += 0; }"),
        ("a key of for-in, caught", "try { for (var k in new Proxy({}, { ownKeys() { return ['a']; }, getOwnPropertyDescriptor() { e.message; } })) ; } catch (x) { n += 100; }"),
        ("an iterator, caught", "try { for (var x of { [Symbol.iterator]() { return { next() { return { done: e.message !== 1 }; } }; } }) ; } catch (x) { n += 100; }"),
        ("caught", "try { return e.message; } catch (e) { n += 100; } finally { n += 1000; }"),
    ] {
        stops_where_it_is(name, reads, "return inner(e);");
    }
}

/// The function that stops is called straight from compiled code, and its caller has the handler.
#[test]
fn a_stop_passes_the_handlers_of_a_compiled_caller() {
    for (name, calls) in [
        ("catch", "try { return inner(e); } catch (x) { n += 100; }"),
        ("finally", "try { return inner(e); } finally { n += 1000; }"),
        ("both", "try { return inner(e); } catch (x) { n += 100; } finally { n += 1000; }"),
        ("a loop in it", "for (var k = 0; k < 2; k++) { try { inner(e); } catch (x) { n += 100; } finally { n += 1000; } }"),
    ] {
        stops_where_it_is(name, "return e.message;", calls);
        let vm = vm(true);
        run(&vm, &program("return e.message;", calls)).expect("runs");
        let before = vm.jit_helper_calls();
        run(&vm, "for (var i = 0; i < 100; i++) outer({ message: 0 });").expect("runs");
        // The VM makes the calls of a function with a `finally`: `outer`'s 100 at most, and none of `inner`'s, but the first.
        let through_vm = vm.jit_helper_calls() - before;
        assert!(through_vm < 110, "{name}: the calls of `inner` are straight ones, {through_vm}");
        stops_where_it_is(name, "if (n && { valueOf() { return e.message; } } < 1) return 1;", calls);
    }
}

/// Defines `inner` and `outer`, calls them until they are compiled, and leaves an error in `bad`.
fn program(reads: &str, calls: &str) -> String {
    format!(
        "var n = 0, bad; try {{ (3)(); }} catch (e) {{ bad = e; }}
         function inner(e) {{ n++; {reads} }}
         function outer(e) {{ n += 10; {calls} }}
         for (var i = 0; i < 40; i++) outer({{ message: 0 }});
         n = 0;"
    )
}

/// `outer` does `calls` after its count, and `inner`, which it calls, does `reads` after its own: a run that stops there
/// has counted each once, and runs no handler.
fn stops_where_it_is(name: &str, reads: &str, calls: &str) {
    let source = program(reads, calls) + " outer(bad);";
    let after = |jit: bool| {
        let vm = vm(jit);
        let end = run(&vm, &source);
        assert!(matches!(end, Err(Halt::Unsupported(_))), "{name}, jit {jit}: {end:?}");
        run(&vm, "print(n);").expect("goes on");
        (end, vm.output())
    };
    let plain = after(false);
    assert_eq!(plain.1, ["11"], "{name}");
    assert_eq!(after(true), plain, "{name}");
}

/// With the heap full, a run ends at the object there is no room for, in a function that compiled code calls straight:
/// what was done before it is done once.
#[test]
fn a_full_heap_ends_compiled_calls_where_they_are() {
    const FILL: &str = "var outside = 0, inside = 0, made = 0, last = null;
        function inner(last) { inside++; return { last }; }
        function outer(last) { outside++; return inner(last); }
        for (;;) { last = outer(last); made++; }";
    for jit in [false, true] {
        let mut vm = Vm::new(HeapStore::with_heap_most(1 << 16, 4 << 20)).expect("vm");
        vm.set_jit_enabled(jit);
        // A time limit: the run would be interrupted, which is another end than the one expected.
        let (word, (ended, limit)) = (Arc::new(AtomicU64::new(0)), mpsc::channel::<()>());
        vm.set_interrupt(word.clone(), 1);
        std::thread::spawn(move || {
            if limit.recv_timeout(Duration::from_secs(60)) == Err(mpsc::RecvTimeoutError::Timeout) {
                word.store(1, Ordering::Release);
            }
        });
        sg_builtins::install(&vm).expect("builtins");
        // Loaded while there is room; it makes room before it prints.
        let look = sg_bytecode::compile("last = null; print(outside - made, inside - made, made > 1000);", 1 << 20).expect("compiles");
        let look = vm.load(&look).expect("verifies");
        assert_eq!(run(&vm, FILL), Err(Halt::Unsupported("out of memory")), "jit {jit}");
        drop(ended);
        vm.run(look).expect("goes on");
        assert_eq!(vm.output(), ["1 1 true"], "jit {jit}");
    }
}

/// With no memory left for machine code, functions stay in the interpreter, next to those that are compiled.
#[test]
fn functions_run_on_without_memory_for_machine_code() {
    let mut source = String::from("var total = 0; function add(a, b) { return a + b; }\n");
    for i in 0..300 {
        let work = "x = add(x, 1); ".repeat(60);
        source += &format!("function f{i}(x) {{ {work} return add(x, {i}); }}\n");
    }
    source += "for (var r = 0; r < 12; r++) {";
    for i in 0..300 {
        source += &format!(" total += f{i}(r);");
    }
    source += "} print(total);";
    let expected = (0..12).flat_map(|r| (0..300).map(move |i| r + 60 + i)).sum::<i64>().to_string();
    for limit in [0, 1 << 20, 2 << 20, usize::MAX] {
        let vm = vm(true);
        vm.set_jit_memory_limit(limit);
        assert_eq!(run(&vm, &source), Ok(()), "{limit} bytes");
        assert_eq!(vm.output(), [expected.clone()], "{limit} bytes");
        let (bytes, refused) = vm.jit_memory();
        if vm.jit_enabled() {
            assert!(bytes <= limit && (bytes > 0) == (limit > 0), "{bytes} of {limit} bytes");
            assert_eq!(refused > 0, limit != usize::MAX, "{refused} functions without memory, {limit} bytes");
        }
    }
}
