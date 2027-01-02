//! Operations of a function that run the page's code without a call in the source: `...`, conversions, `instanceof`,
//! iterators, accessors and proxies. What is thrown there has the function that does it in its frames, at the line
//! that Chrome 148 has, in the interpreter and in machine code. The cases and Chrome's answers are cft148.txt, made by
//! record.mjs beside it.

use sg_store::HeapStore;
use sg_vm::{Halt, ScriptOrigin, Vm};

const CHROME: &str = include_str!("../../../docs/diagnostics/2026-12-31/implicit_call_stacks/cft148.txt");
/// The same for errors that the engine makes itself: from `new` of what is no constructor to a stack that is too deep.
const CHROME_OWN: &str = include_str!("../../../docs/diagnostics/2026-12-31/implicit_call_stacks/own148.txt");

/// Wrong for another reason, and right one day: then the name goes from here. The compiler's own throw after an iterator is
/// closed counts as a new one, at the pattern; a class's default constructor has no place in the source.
const NOT_YET: [&str; 3] = ["array pattern", "rest of an array pattern", "field initialiser"];

/// As [`NOT_YET`], for the text: names that ours does not have as Chrome has them. They are those of
/// methods and accessors with a symbol or an index for a key and of a class's fields, and an async function's before it waits.
const TEXT_NOT_YET: [&str; 12] = [
    "field initialiser",
    "toPrimitive",
    "hasInstance",
    "iterator start",
    "index read",
    "index written",
    "symbol read",
    "symbol written",
    "field of a proxy",
    "field of a typed array",
    "await of a getter then",
    "return of a getter then",
];

/// Native methods that have no line in a stack yet, as Chrome names them.
const NATIVE_NOT_YET: [&str; 6] = [
    "Array.sort (<anonymous>)",
    "String.replace (<anonymous>)",
    "Array.from (<anonymous>)",
    "JSON.stringify (<anonymous>)",
    "o.next (<anonymous>)",
    "g.next (<anonymous>)",
];

/// Of the errors that the engine makes itself: a method that throws before it calls anything has no line of its own yet, and
/// a constructor that ends without `super()` is left before its error is made.
const OWN_NOT_YET: [&str; 4] =
    ["a class as a callback", "a number as a callback", "a derived class without super", "a derived class without super, spread"];

fn vm(jit: bool) -> Vm<HeapStore> {
    let vm = Vm::new(HeapStore::new(1 << 18, 0)).expect("vm");
    vm.set_jit_enabled(jit);
    sg_builtins::install(&vm).expect("builtins");
    vm.set_allow_unworded_messages(true);
    vm
}

/// Name, lines 2 and 4 of the script, and the frames of its `Error`.
fn cases(recorded: &'static str) -> Vec<[&'static str; 4]> {
    let (version, cases) = recorded.split_once('\n').expect("a first line");
    assert_eq!(version, "Chrome 148.0.7778.216");
    let lines: Vec<&str> = cases.lines().collect();
    lines.chunks(4).map(|c| c.try_into().expect("four lines")).collect()
}

/// The lines of the script's frames, the innermost first. `turns`: how often `run` has run and thrown before.
fn thrown(jit: bool, turns: u32, declared: &str, does: &str) -> (Vec<u32>, Vec<String>) {
    let vm = vm(jit);
    let source = format!(
        "function say() {{ throw new Error('m'); }}\n{declared}\nfunction run() {{\n  {does}\n}} for (var i = 0; i < {turns}; i++) try {{ run(); }} catch (e) {{}}\nrun();\n"
    );
    let main = sg_bytecode::compile(&source, 1 << 20).expect("compiles");
    let ended = vm.run(vm.load(&main).expect("verifies"));
    // What a promise is made of catches what is thrown there.
    let caught = matches!(ended, Ok(_)) && does.starts_with("(async");
    assert!(caught || matches!(ended, Err(Halt::Throw)), "{does}");
    let frames = vm.take_throw_frames();
    let names = frames.iter().map(|f| format!("{} {}:{}", f.function, f.line, f.column)).collect();
    (frames.iter().map(|f| f.line).collect(), names)
}

#[test]
fn the_function_that_runs_page_code_by_an_operation_is_in_the_frames() {
    let mut wrong = Vec::new();
    assert_eq!(cases(CHROME).len(), 81);
    for [name, declared, does, stack] in cases(CHROME) {
        // A native method has no line, and is no frame of a report.
        let chrome: Vec<u32> = stack
            .split(" | ")
            .filter_map(|frame| frame.rsplit(' ').next()?.split_once(':')?.0.parse().ok())
            .collect();
        for (jit, turns) in [(false, 0), (true, 0), (true, 40)] {
            let (ours, names) = thrown(jit, turns, declared, does);
            if (ours != chrome) != NOT_YET.contains(&name) {
                wrong.push(format!("{name}, compiled {jit}, after {turns} turns: {}\n    Chrome: {stack}", names.join(" | ")));
            }
        }
    }
    assert!(wrong.is_empty(), "{} not as expected:\n{}", wrong.len(), wrong.join("\n"));
}

/// `Array.fromAsync` closes its iterator with code of its own. Chrome's answer is in pairs148.json.
#[test]
fn an_error_in_a_callback_of_from_async_keeps_its_frames() {
    let first = "function say() { throw new Error(\"m\"); }\nvar it = { [Symbol.iterator]() { return this; }, next() { return { done: false }; }, return() { try { JSON.parse(\"{\"); } catch (e) {} return {}; } };";
    let second = "\nArray.fromAsync(it, function cb() { say(); });";
    for jit in [false, true] {
        let vm = vm(jit);
        for source in [first, second] {
            let ended = vm.run(vm.load(&sg_bytecode::compile(source, 1 << 20).expect("compiles")).expect("verifies")).map(|_| ());
            assert_eq!(ended, Ok(()));
        }
        assert_eq!(vm.run_jobs(), Ok(()));
        let frames: Vec<_> = vm.take_throw_frames().into_iter().map(|f| format!("{} {}:{}", f.function, f.line, f.column)).collect();
        assert_eq!(frames, ["say 1:18", "cb 2:37"], "compiled {jit}");
    }
}

/// The `length` of an array is converted as the language says. Chrome refuses the field before that, so the interpreter is
/// compared with machine code here.
#[test]
fn a_field_that_is_the_length_of_an_array_is_in_the_frames() {
    let declared = "var P = new Proxy({}, { defineProperty: function trap() { say(); } }); function plain() { Reflect.defineProperty(P, 'x', { value: 1 }); } \
         class T extends (function R() { return []; }) { length = { valueOf: function vo() { plain(); return 0; } }; }";
    let (_, compiled) = thrown(true, 40, declared, "new T();");
    let names: Vec<&str> = compiled.iter().filter_map(|frame| frame.split(' ').next()).collect();
    assert_eq!(names[..4], ["say", "trap", "plain", "vo"], "{compiled:?}");
    assert_eq!(thrown(false, 0, declared, "new T();").1, compiled);
}

/// A function in a block of a script writes the global `var` of its name, which may have a setter by then. Chrome's
/// answer is pairs148.json, made with the other one.
#[test]
fn a_script_that_writes_a_global_by_a_declaration_is_in_the_frames() {
    let first = "function say() { throw new Error(\"m\"); }\nObject.defineProperty(globalThis, \"gs\", { set() { say(); }, configurable: true });";
    let second = "\n{ function gs() {} }";
    for jit in [false, true] {
        let vm = vm(jit);
        let run = |source: &str| vm.run(vm.load(&sg_bytecode::compile(source, 1 << 20).expect("compiles")).expect("verifies")).map(|_| ());
        assert_eq!((run(first), run(second)), (Ok(()), Err(Halt::Throw)));
        let frames: Vec<_> = vm.take_throw_frames().into_iter().map(|f| format!("{} {}:{}", f.function, f.line, f.column)).collect();
        assert_eq!(frames, ["say 1:18", "set 2:51", " 2:19"], "compiled {jit}");
    }
}

/// A frame without the kind of `this` and the other name of a method, which ours does not say, and without the column: that
/// of an operator is Chrome's only for some.
fn function_and_line(frame: &str) -> String {
    let Some((name, at)) = frame.rsplit_once(' ').filter(|_| !frame.contains("(<")) else {
        return frame.split(':').next().unwrap_or("").to_owned();
    };
    let name = name.split(" [as ").next().unwrap_or("").rsplit('.').next().unwrap_or("");
    format!("{name} {}", at.split(':').next().unwrap_or(""))
}

/// The frames of `e.stack`, as the recording has them. `turns` as for [`thrown`].
fn stack(jit: bool, turns: u32, declared: &str, does: &str) -> String {
    let vm = vm(jit);
    // The Error is made in the column where it is in the recording.
    let source = format!(
        "function say(){{throw E=new Error('m'); }}\n{declared}\nfunction run() {{\n  {does}\n}} for (var i = 0; i < {turns}; i++) try {{ run(); }} catch (e) {{}}\nrun();\n"
    );
    let _ = vm.run(vm.load(&sg_bytecode::compile(&source, 1 << 20).expect("compiles")).expect("verifies"));
    let told = vm.run(vm.load(&sg_bytecode::compile("print(E.stack);", 1 << 20).expect("compiles")).expect("verifies"));
    assert_eq!(told.map(|_| ()), Ok(()), "{does}");
    let text = vm.output().join("\n");
    let frames = text.lines().skip(1).map(|line| line.trim_start().trim_start_matches("at ").replace("(<anonymous>:", "").replace("<anonymous>:", ""));
    frames.map(|f| if f.contains("(<") { f } else { f.replace(')', "") }).collect::<Vec<_>>().join(" | ")
}

#[test]
fn a_stack_goes_on_with_the_function_that_runs_page_code_by_an_operation() {
    let mut wrong = Vec::new();
    for [name, declared, does, chrome] in cases(CHROME) {
        let chrome = chrome.split(" | ").filter(|frame| !NATIVE_NOT_YET.contains(frame)).map(function_and_line).collect::<Vec<_>>().join(" | ");
        for (jit, turns) in [(false, 0), (true, 0), (true, 40)] {
            let ours = stack(jit, turns, declared, does);
            // Both come of one walk: what a report has, the text has. The report of [`NOT_YET`] is of where the error goes on.
            let lines = |frames: &mut dyn Iterator<Item = &str>| frames.filter_map(|f| f.rsplit(' ').next()?.split_once(':')?.0.parse::<u32>().ok()).collect::<Vec<_>>();
            let same = lines(&mut ours.split(" | ")) == thrown(jit, turns, declared, does).0;
            assert!(same != NOT_YET.contains(&name), "{name}, compiled {jit}, after {turns} turns: {ours}");
            let ours = ours.split(" | ").map(function_and_line).collect::<Vec<_>>().join(" | ");
            if (ours != chrome) != TEXT_NOT_YET.contains(&name) {
                wrong.push(format!("{name}, compiled {jit}, after {turns} turns:\n    ours   {ours}\n    Chrome {chrome}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} not as expected:\n{}", wrong.len(), wrong.join("\n"));
}

/// Runs `scripts`, each as code of its origin, and the last has to throw. The frames of `e.stack`, and those of the report.
fn both(jit: bool, scripts: &[(&str, Option<bool>, &str)]) -> (Vec<String>, Vec<(String, Option<bool>)>) {
    let vm = vm(jit);
    let mut ended = Ok(());
    for (name, withheld, source) in scripts {
        let main = sg_bytecode::compile(source, 1 << 20).expect("compiles");
        ended = vm.run(vm.load_with_origin(&main, ScriptOrigin { name: (*name).into(), withheld: *withheld }).expect("verifies")).map(|_| ());
    }
    assert_eq!(ended, Err(Halt::Throw));
    let report = vm.take_throw_frames().into_iter().map(|f| (format!("{}:{}", f.origin.name, f.line), f.origin.withheld)).collect();
    let cx = vm.scope();
    let error = cx.caught().expect("an error");
    let text = cx.get(error, cx.key("stack").expect("a key")).and_then(|text| cx.to_units(text)).expect("a stack");
    let text = String::from_utf16_lossy(&text);
    (text.lines().skip(1).map(|line| line.trim_start().trim_start_matches("at ").to_owned()).collect(), report)
}

const SAY: &str = "function say() { throw new Error('m'); }";

/// How often the last script has run its function before: not at all, and until it is compiled.
fn turns(body: &str) -> [String; 2] {
    [0, 40].map(|n| format!("{body}\nfor (var i = 0; i < {n}; i++) try {{ run(); }} catch (e) {{}}\nrun();"))
}

/// Every operation and native method counts for `Error.stackTraceLimit`: a shorter stack is the start of the long one.
#[test]
fn the_limit_of_a_stack_counts_the_frames_under_an_operation() {
    let body = "var o = { valueOf() { return say(...[1]); } };\nfunction run() { [1].forEach(() => +o); }";
    for jit in [false, true] {
        for source in turns(body) {
            let limited = |limit: u32| both(jit, &[("a.js", Some(false), &format!("{SAY}\nError.stackTraceLimit = {limit};")), ("b.js", Some(false), &source)]).0;
            let all = limited(50);
            let names: Vec<&str> = all.iter().map(|frame| frame.split(" (").next().unwrap_or("")).collect();
            assert_eq!(names, ["say", "valueOf", "b.js:2:37", "Array.forEach", "run", "b.js:4:1"], "compiled {jit}");
            for limit in 0..all.len() {
                assert_eq!(limited(limit as u32), all[..limit], "compiled {jit}, limit {limit}");
            }
        }
    }
}

/// `Error.captureStackTrace(error, f)` leaves out `f` and what is above it also where operations are between.
#[test]
fn a_function_under_an_operation_can_be_left_out() {
    let body = "var o = { valueOf() { var e = new Error('m'); Error.captureStackTrace(e, inner); throw e; } };
function inner() { return +o; }\nfunction run() { return inner(...[1]); }";
    for jit in [false, true] {
        for source in turns(body) {
            let (text, _) = both(jit, &[("a.js", Some(false), &source)]);
            assert_eq!(text, ["run (a.js:3:25)", "a.js:5:1"], "compiled {jit}");
        }
    }
}

/// A script of another origin whose errors are withheld keeps its frames in the text, which only the page's own code can
/// read, and the report says of each frame whether it is withheld.
#[test]
fn a_withheld_script_s_frames_under_an_operation_say_so() {
    let theirs = "var theirs = { valueOf() { return say(...[1]); } };";
    for jit in [false, true] {
        for source in turns("function run() { return +theirs; }") {
            let (text, report) = both(jit, &[("own.js", Some(false), SAY), ("their.js", Some(true), theirs), ("page.js", Some(false), &source)]);
            assert_eq!(text, ["say (own.js:1:24)", "valueOf (their.js:1:35)", "run (page.js:1:26)", "page.js:3:1"], "compiled {jit}");
            let frames = [("own.js:1", false), ("their.js:1", true), ("page.js:1", false), ("page.js:3", false)];
            assert_eq!(report, frames.map(|(at, withheld)| (at.to_owned(), Some(withheld))), "compiled {jit}");
        }
    }
}

/// What the embedder's code does between two functions of the page is not in the text, nor are the native methods that it
/// calls. The report has its frames, marked as such.
#[test]
fn the_embedder_s_functions_under_an_operation_are_left_out() {
    let theirs = "function dispatch(f) { [1].forEach(function each() { return +{ valueOf: f }; }); }";
    for jit in [false, true] {
        for source in turns("function heard() { say(...[1]); }\nfunction run() { dispatch(...[heard]); }") {
            let (text, report) = both(jit, &[("own.js", Some(false), SAY), ("host.js", None, theirs), ("page.js", Some(false), &source)]);
            assert_eq!(text, ["say (own.js:1:24)", "heard (page.js:1:20)", "run (page.js:2:18)", "page.js:4:1"], "compiled {jit}");
            let origins: Vec<Option<bool>> = report.iter().map(|(_, withheld)| *withheld).collect();
            assert_eq!(origins, [Some(false), Some(false), None, None, Some(false), Some(false)], "compiled {jit}: {report:?}");
        }
    }
}

/// `new.target` gives the new object its prototype: by a getter, or one that it inherits. The answers are Chrome's.
#[test]
fn a_bound_function_as_new_target_is_asked_for_its_prototype() {
    let source = "function K() {} class P {} class Q extends P {} var o = {}, n = 0;
        var B = function () {}.bind(); Object.defineProperty(B, 'prototype', { get() { n++; return o; } });
        var N = function () {}.bind(); Object.defineProperty(N, 'prototype', { get() { return null; } });
        function proto(f, target) { return Object.getPrototypeOf(Reflect.construct(f, [], target)); }
        for (var i = 1; i <= 40; i++) {
            var all = [proto(K, B) === o, proto(class extends P {}, B) === o, n === 2 * i, proto(K, Q.bind()) === P.prototype,
                proto(K, K.bind()) === Object.prototype, proto(K, N) === Object.prototype];
            if (all.includes(false)) throw all.join();
        }";
    for jit in [false, true] {
        let vm = vm(jit);
        let ended = vm.run(vm.load(&sg_bytecode::compile(source, 1 << 20).expect("compiles")).expect("verifies"));
        assert_eq!(ended.map(|_| ()), Ok(()), "compiled {jit}");
    }
}

/// The function at work is in the stack of an error that the engine makes itself, also where it is made before anything is
/// called, and what comes next is its caller.
#[test]
fn an_error_of_the_engine_s_own_starts_where_chrome_s_does() {
    let mut wrong = Vec::new();
    assert_eq!(cases(CHROME_OWN).len(), 24);
    for [name, declared, does, chrome] in cases(CHROME_OWN) {
        let chrome: Vec<String> = chrome.split(" | ").map(function_and_line).collect();
        let lines: Vec<&str> = chrome.iter().filter(|frame| !frame.contains("(<")).filter_map(|frame| frame.rsplit(' ').next()).collect();
        for (jit, turns) in [(false, 0), (true, 0), (true, 40)] {
            let source = format!("{SAY}\n{declared}\nfunction run() {{\n  {does}\n}} for (var i = 0; i < {turns}; i++) try {{ run(); }} catch (e) {{}}\nrun();\n");
            let (text, report) = both(jit, &[("a.js", Some(false), &source)]);
            let text: Vec<String> = text.iter().map(|f| if f.contains("(<") { f.clone() } else { function_and_line(&f.replace("(a.js:", "").replace("a.js:", "").replace(')', "")) }).collect();
            // A report has more frames than a stack.
            let report: Vec<&str> = report.iter().filter_map(|(at, _)| at.strip_prefix("a.js:")).take(lines.len()).collect();
            if (text != chrome || report != lines) != OWN_NOT_YET.contains(&name) {
                wrong.push(format!("{name}, compiled {jit}, after {turns} turns:\n    text   {text:?}\n    report {report:?}\n    Chrome {chrome:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} not as expected:\n{}", wrong.len(), wrong.join("\n"));
}
