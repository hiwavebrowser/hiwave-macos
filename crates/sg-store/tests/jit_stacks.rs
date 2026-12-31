//! Stack traces and the depth of calls are the same whether code runs in the interpreter, in machine code, or in a mix
//! of both. (Where there is no machine code, both runs are the interpreter's.)

use sg_store::HeapStore;
use sg_vm::{Halt, ThrowFrame, Vm};

const COMPILED: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

fn vm(jit: bool, gc_stress: u32) -> Vm<HeapStore> {
    let vm = Vm::new(HeapStore::new(1 << 18, gc_stress)).expect("vm");
    vm.set_jit_enabled(jit);
    sg_builtins::install(&vm).expect("builtins");
    // As in the app.
    vm.set_allow_unworded_messages(true);
    vm
}

fn run(vm: &Vm<HeapStore>, source: &str) -> Result<(), Halt> {
    let main = sg_bytecode::compile(source, 1 << 20).expect("program compiles");
    vm.run(vm.load(&main).expect("verifies")).map(|_| ())
}

/// Definitions of `run()`, which gives a stack or throws.
const PROGRAMS: &[(&str, &str)] = &[
    ("new Error", "function c() { return new Error('m').stack; }\nfunction b(x) {\n  return c(x);\n}\nfunction run() { return b(1); }"),
    ("new Error in a branch", "function c(n) { if (n) return new Error('m').stack; return '' + c(n + 1); }\nfunction run() { return c(0); }"),
    ("a property of null", "function c(o) { return o.x; }\nfunction b(o) { return 1 + c(o); }\nfunction run() { return b(null); }"),
    ("a property set on null", "function c(o) { o.x = 1; }\nfunction b(o) { c(o); }\nfunction run() { b(null); }"),
    ("an element of null", "function c(o, k) { return o[k]; }\nfunction b(o) { return 1 + c(o, 'k'); }\nfunction run() { return b(null); }"),
    ("an element set on null", "function c(o, k) { o[k] = 1; }\nfunction b(o) { c(o, 'k'); }\nfunction run() { b(null); }"),
    ("an unknown name", "function c() { return nowhere; }\nfunction b() { return 1 + c(); }\nfunction run() { return b(); }"),
    ("an assignment to a constant", "const k = 1;\nfunction c() { k = 2; }\nfunction b() { c(); }\nfunction run() { b(); }"),
    ("a name before its declaration", "function c() { x; let x; }\nfunction b() { c(); }\nfunction run() { b(); }"),
    ("a call of no function", "function c(f) { return f(); }\nfunction b() { return 1 + c(3); }\nfunction run() { return b(); }"),
    ("new of no constructor", "function c(f) { return new f(); }\nfunction b() { return 1 + c(3); }\nfunction run() { return b(); }"),
    ("a class called without new", "class K {}\nfunction c() { return K(); }\nfunction b() { return 1 + c(); }\nfunction run() { return b(); }"),
    ("a comparison", "function c(a) { if (a < 1) return 1; return 2; }\nfunction b() { return 1 + c(Symbol()); }\nfunction run() { return b(); }"),
    ("an operator", "function c(a) { return a * 2; }\nfunction b() { return 1 + c(Symbol()); }\nfunction run() { return b(); }"),
    ("for-of over a number", "function c(a) { for (var x of a) return x; }\nfunction b() { return 1 + c(5); }\nfunction run() { return b(); }"),
    ("a throw in a native function", "function c() { return [].reduce(function () {}); }\nfunction b() { return 1 + c(); }\nfunction run() { return b(); }"),
    ("caught and thrown again", "function c(o) { return o.x; }\nfunction b(o) { try { return c(o); } catch (e) { throw e; } }\nfunction run() { return b(null); }"),
    ("caught and thrown anew", "function c(o) { return o.x; }\nfunction b(o) { try { return c(o); } catch (e) { return new Error('m').stack; } }\nfunction run() { return b(null); }"),
    ("no error thrown", "function c() { throw 'text'; }\nfunction b() { c(); }\nfunction run() { b(); }"),
    ("map", "function c() { return new Error('m').stack; }\nfunction b() { return [1].map(function (v) { return c(v); })[0]; }\nfunction run() { return b(); }"),
    ("forEach", "function c() { return new Error('m').stack; }\nfunction b() { var s; [1].forEach(function (v) { s = c(v); }); return s; }\nfunction run() { return b(); }"),
    ("sort", "function c() { return new Error('m').stack; }\nfunction b() { var s; [1, 2].sort(function () { s = c(); return 0; }); return s; }\nfunction run() { return b(); }"),
    ("a native callback", "function b() { return ['m'].map(Error)[0].stack; }\nfunction run() { return b(); }"),
    ("call", "function c() { return new Error('m').stack; }\nfunction b() { return c.call(1, 2); }\nfunction run() { return b(); }"),
    ("call of a native function", "function b() { return Error.call(null, 'm').stack; }\nfunction run() { return b(); }"),
    ("apply", "function c() { return new Error('m').stack; }\nfunction b() { return c.apply(1, [2]); }\nfunction run() { return b(); }"),
    ("a bound function", "function c() { return new Error('m').stack; }\nvar g = c.bind(1);\nfunction b() { return g(2); }\nfunction run() { return b(); }"),
    ("a getter", "function c() { return new Error('m').stack; }\nvar o = { get g() { return c(); } };\nfunction b() { return o.g; }\nfunction run() { return b(); }"),
    ("a getter of a prototype", "class P { get g() { return new Error('m').stack; } }\nvar o = new P;\nfunction b() { return o.g; }\nfunction run() { return b(); }"),
    ("a setter of a prototype", "class P { set g(v) { throw new Error('m'); } }\nvar o = new P;\nfunction b() { o.g = 1; }\nfunction run() { b(); }"),
    ("a conversion", "function c() { return new Error('m').stack; }\nvar o = { toString() { return c(); } };\nfunction b() { return '' + o; }\nfunction run() { return b(); }"),
    ("a proxy", "function c() { return new Error('m').stack; }\nvar p = new Proxy({}, { get() { return c(); } });\nfunction b() { return p.x; }\nfunction run() { return b(); }"),
    ("a constructor", "function K() { this.s = new Error('m').stack; }\nfunction b() { return new K().s; }\nfunction run() { return b(); }"),
    ("a class", "class A { constructor() { this.s = new Error('m').stack; } }\nclass K extends A {}\nfunction b() { return new K().s; }\nfunction run() { return b(); }"),
    ("captureStackTrace", "function c(o) { Error.captureStackTrace(o, b); return o.stack; }\nfunction b() { return c({}); }\nfunction a() { return b(); }\nfunction run() { return a(); }"),
    ("captureStackTrace without its function", "function c(o) { Error.captureStackTrace(o, Map); return o.stack; }\nfunction b() { return c({}); }\nfunction run() { return b(); }"),
    ("ten frames of many", "function c(n) { return n ? c(n - 1) : new Error('m').stack; }\nfunction run() { return c(40); }"),
    ("all of many frames", "Error.stackTraceLimit = Infinity;\nfunction c(n) { return n ? c(n - 1) : new Error('m').stack; }\nfunction run() { return c(90); }"),
    ("many frames in turn", "Error.stackTraceLimit = 60;\nfunction c(n) { return n ? [n].map(d)[0] : new Error('m').stack; }\nfunction d(n) { return c(n - 1); }\nfunction run() { return c(20); }"),
    ("more arguments than registers near", "function c() { return new Error('m').stack; }\nfunction b(x) { return c(x, x, x, x, x, x, x, x); }\nfunction run() { return b(1); }"),
];

/// Calls `run()` 40 times, so that all of its functions are compiled on the way, and prints every new answer.
const WARM_UP: &str = "\nvar seen = '';\nfor (var i = 0; i < 40; i++) {\n  var s;\n  try { s = run(); } catch (e) { s = 'thrown ' + (e && e.stack || e); }\n  if (s !== seen) print(s);\n  seen = s;\n}\n";

#[test]
fn a_stack_is_the_same_in_compiled_code() {
    let mut different = Vec::new();
    for (name, program) in PROGRAMS {
        let source = format!("{program}{WARM_UP}");
        let plain = vm(false, 0);
        assert_eq!(run(&plain, &source), Ok(()), "{name}");
        assert_eq!(plain.output().len(), 1, "{name}: one stack: {:?}", plain.output());
        for gc_stress in [0, 31] {
            let compiled = vm(true, gc_stress);
            assert_eq!(run(&compiled, &source), Ok(()), "{name}");
            if compiled.output() != plain.output() {
                different.push(format!("{name}, collecting: {}: {:#?} not {:#?}", gc_stress != 0, compiled.output(), plain.output()));
            }
        }
    }
    assert!(different.is_empty(), "{}", different.join("\n"));
}

/// What the traces above say, for some of them: with V8's names and places.
#[test]
fn a_stack_goes_through_native_calls() {
    let last = |name: &str| {
        let (_, program) = PROGRAMS.iter().find(|(n, _)| *n == name).expect("a program");
        let vm = vm(true, 0);
        run(&vm, &format!("{program}{WARM_UP}")).expect("runs");
        let lines: Vec<String> = vm.output().last().expect("a stack").lines().skip(1).map(|l| l.trim().to_owned()).collect();
        lines
    };
    assert_eq!(last("new Error"), ["at c (<anonymous>:1:23)", "at b (<anonymous>:3:10)", "at run (<anonymous>:5:25)", "at <anonymous>:9:13"]);
    assert_eq!(last("call"), ["at c (<anonymous>:1:23)", "at b (<anonymous>:2:25)", "at run (<anonymous>:3:25)", "at <anonymous>:7:13"]);
    let map = last("map");
    assert_eq!(map[0], "at c (<anonymous>:1:23)");
    assert_eq!(map[2..], ["at Array.map (<anonymous>)", "at b (<anonymous>:2:27)", "at run (<anonymous>:3:25)", "at <anonymous>:7:13"]);
}

/// Native functions that a trace leaves out and goes on under. The places are V8's (Chrome 148.0.7778.216).
#[test]
fn a_stack_goes_through_apply_and_bound_functions() {
    const SCRIPT: &str = "function c() { return new Error('m').stack; }
function K() { this.s = new Error('m').stack; }
var many = c.bind(1, 2), New = K.bind(1, 2);
function b1() { return c.apply(1, [2]); }
function b2() { return c.apply(1); }
function b3() { return c.apply(1, { length: 1, 0: 2 }); }
function b4() { return Reflect.apply(c, 1, [2]); }
function b5() { return Reflect.apply(c, 1, { length: 0 }); }
function b6() { return many(3); }
function b7() { return new New(3).s; }
function b8() { return Reflect.construct(K, []).s; }
function b9() { return c.apply(1, arguments); }
function b10() { return Reflect.apply(Error, null, ['m']).stack; }
for (var i = 0; i < 40; i++) [b1, b2, b3, b4, b5, b6, b7, b8, b9, b10].forEach(function run(b) { if (i % 39 === 0) print(b()); else b(); });
";
    let expected = [
        ("at c (<anonymous>:1:23)", "at b1 (<anonymous>:4:26)"),
        ("at c (<anonymous>:1:23)", "at b2 (<anonymous>:5:26)"),
        ("at c (<anonymous>:1:23)", "at b3 (<anonymous>:6:26)"),
        ("at c (<anonymous>:1:23)", "at b4 (<anonymous>:7:32)"),
        ("at c (<anonymous>:1:23)", "at b5 (<anonymous>:8:32)"),
        ("at c (<anonymous>:1:23)", "at b6 (<anonymous>:9:24)"),
        ("at new K (<anonymous>:2:25)", "at b7 (<anonymous>:10:24)"),
        ("at new K (<anonymous>:2:25)", "at b8 (<anonymous>:11:32)"),
        ("at c (<anonymous>:1:23)", "at b9 (<anonymous>:12:26)"),
        ("", "at b10 (<anonymous>:13:33)"),
    ];
    for jit in [false, true] {
        let vm = vm(jit, 0);
        run(&vm, SCRIPT).expect("runs");
        let output = vm.output();
        assert_eq!(output.len(), 2 * expected.len(), "the first and the last turn");
        for (i, stack) in output.iter().enumerate() {
            let lines: Vec<&str> = stack.lines().skip(1).map(str::trim).collect();
            let (made, called) = expected[i % expected.len()];
            let own: Vec<&str> = [made, called].into_iter().filter(|l| !l.is_empty()).collect();
            assert_eq!(lines[..own.len()], own, "compiled {jit}, stack {i}");
            let under = &lines[own.len()..];
            assert!(under.len() == 3 && under[0].starts_with("at run (") && under[1] == "at Array.forEach (<anonymous>)", "compiled {jit}, stack {i}: {under:?}");
        }
    }
}

/// A native method can be the callback of another: each has its line and counts. The lines are V8's (Chrome
/// 148.0.7778.216), with `c` for its `Number.c`.
#[test]
fn a_stack_has_every_native_method() {
    const SCRIPT: &str = "function say() { if (loud) print(new Error('m').stack); }
function one() { [function c() { say(); }].forEach(Array.prototype.map, [1]); }
function two() { [function c() { say(); return true; }].some(Array.prototype.filter, [1]); }
function three() { [[1]].forEach(function d(a) { [function c() { say(); }].map(Array.prototype.forEach, a); }); }
function limit(n) { Error.stackTraceLimit = n; one(); Error.stackTraceLimit = 10; }
for (var i = 0; i < 40; i++) { var loud = i % 39 === 0; one(); two(); three(); limit(3); limit(4); }
";
    let expected: [&[&str]; 5] = [
        &["say 1:34", "c 2:34", "Array.map", "Array.forEach", "one 2:44", "6:57"],
        &["say 1:34", "c 3:34", "Array.filter", "Array.some", "two 3:57", "6:64"],
        &["say 1:34", "c 4:66", "Array.forEach", "Array.map", "d 4:76", "Array.forEach", "three 4:26", "6:71"],
        &["say 1:34", "c 2:34", "Array.map"],
        &["say 1:34", "c 2:34", "Array.map", "Array.forEach"],
    ];
    for jit in [false, true] {
        let vm = vm(jit, 0);
        run(&vm, SCRIPT).expect("runs");
        let output = vm.output();
        assert_eq!(output.len(), 2 * expected.len(), "the first and the last turn");
        for (i, stack) in output.iter().enumerate() {
            let line = |l: &str| l.trim().trim_start_matches("at ").replace(" (<anonymous>)", "").replace("(<anonymous>:", "").replace("<anonymous>:", "").replace(')', "");
            let lines: Vec<String> = stack.lines().skip(1).map(line).collect();
            assert_eq!(lines, expected[i % expected.len()], "compiled {jit}, stack {i}");
        }
    }
}

/// The frames of an uncaught exception, for a page's error report.
#[test]
fn the_frames_of_a_throw_are_the_same_in_compiled_code() {
    let frames = |jit: bool, thrown: &str| -> Vec<ThrowFrame> {
        let vm = vm(jit, 0);
        let source = format!(
            "function c(o) {{ if (o) return 1; {thrown} }}\nfunction b(o) {{\n  return c(o) + 1;\n}}\n\
             function a(o) {{ return b(o); }}\nfor (var i = 0; i < 40; i++) a(1);\n[0].forEach(function (z) {{ a(z); }});"
        );
        assert_eq!(run(&vm, &source), Err(Halt::Throw), "{thrown}");
        let site = vm.take_throw_site().expect("a place");
        let frames = vm.take_throw_frames();
        assert_eq!((site.line, site.column), (frames[0].line, frames[0].column), "{thrown}");
        frames
    };
    for thrown in ["throw 5;", "throw new Error('m');", "return o.x.y;", "nowhere;", "[].reduce(a);"] {
        let plain = frames(false, thrown);
        let names: Vec<&str> = plain.iter().map(|f| f.function.as_str()).collect();
        assert_eq!(names[..3], ["c", "b", "a"], "{thrown}");
        assert_eq!(frames(true, thrown), plain, "{thrown}");
    }
}

/// An accessor called by an operation of a function, interpreted or compiled, has each caller below it once.
#[test]
fn the_frames_below_an_accessor_are_there_once() {
    for (what, accessor) in [("read", "o.g"), ("written", "o.g = 1"), ("read by key", "o[key]"), ("written by key", "o[key] = 1")] {
        let frames = |jit: bool| -> Vec<ThrowFrame> {
            let vm = vm(jit, 0);
            let source = format!(
                "var key = 'g', end = false, o = {{ get g() {{ return t(); }}, set g(v) {{ t(); }} }};\n\
                 function t() {{ if (end) throw 5; return 1; }}\nfunction c() {{ return {accessor}; }}\n\
                 function b() {{ return c() + 1; }}\nfunction a() {{ return b(); }}\n\
                 for (var i = 0; i < 40; i++) a();\nend = true; a();"
            );
            assert_eq!(run(&vm, &source), Err(Halt::Throw), "{what}");
            vm.take_throw_frames()
        };
        let plain = frames(false);
        let names: Vec<&str> = plain.iter().map(|f| f.function.as_str()).collect();
        assert_eq!((names.len(), names[0], &names[2..5]), (6, "t", &["c", "b", "a"][..]), "{what}: {names:?}");
        assert_eq!(frames(true), plain, "{what}");
    }
}

/// How deep `down` gets before its RangeError.
fn depth(vm: &Vm<HeapStore>, down: &str) -> u32 {
    let source = format!(
        "var n = 0, end = 1e9, name;\n{down}\nfor (var i = 0; i < 40; i++) {{ n = 0; end = 20; down(); }}\n\
         n = 0; end = 1e9; try {{ down(); }} catch (e) {{ name = e.name + ': ' + e.message; }}\nprint(name); print(n);"
    );
    assert_eq!(run(vm, &source), Ok(()), "{down}");
    let output = vm.output();
    assert_eq!(output[0], "RangeError: Maximum call stack size exceeded", "{down}");
    output[1].parse().expect("a number")
}

#[test]
fn compiled_calls_get_as_deep_as_interpreted_ones() {
    let run = || {
        for down in [
            "function down() { if (++n < end) down(); }",
            "function down() { if (++n < end) other(); }\nfunction other() { if (++n < end) down(); }",
            "function down() { if (++n < end) { if (n % 2) down(); else new Down(); } }\nfunction Down() { down(); }",
        ] {
            let at = |jit: bool| {
                let mut vm = vm(jit, 0);
                vm.set_native_stack(48 << 20);
                depth(&vm, down)
            };
            let plain = at(false);
            assert!(plain > 5_000, "{down}: {plain}");
            assert_eq!(at(true), plain, "{down}");
        }
    };
    std::thread::Builder::new().stack_size(64 << 20).spawn(run).expect("a thread").join().expect("ends");
}

/// Compiled code uses the native stack for its calls, so there the VM's share of it is a limit too.
#[test]
fn compiled_calls_keep_to_the_native_stack_limit() {
    for (down, bytes) in [
        ("function down() { if (++n < end) down(); }", 160),
        ("function down() { if (++n < end) other(); }\nfunction other() { if (++n < end) down(); }", 160),
        ("function down() { if (++n < end) [1].forEach(down); }", 160),
        ("var o = { get g() { down(); return 1; } };\nfunction down() { if (++n < end) o.g; }", 160),
    ] {
        const SHARE: usize = 256 << 10;
        let mut vm = vm(true, 0);
        vm.set_native_stack(SHARE);
        let depth = depth(&vm, down);
        assert!(depth > 50, "{down}: {depth}");
        if COMPILED {
            assert!(depth as usize <= SHARE / bytes, "{down}: {depth}");
        }
    }
}
