//! Operations of a function that run the page's code without a call in the source: `...`, conversions, `instanceof`,
//! iterators, accessors and proxies. What is thrown there has the function that does it in its frames, at the line
//! that Chrome 148 has, in the interpreter and in machine code. The cases and Chrome's answers are cft148.txt, made by
//! record.mjs beside it.

use sg_store::HeapStore;
use sg_vm::{Halt, Vm};

const CHROME: &str = include_str!("../../../docs/diagnostics/2026-12-31/implicit_call_stacks/cft148.txt");

/// Wrong for another reason, and right one day: then the name goes from here. The compiler's own throw after an iterator is
/// closed counts as a new one, at the pattern; a class's default constructor has no place in the source.
const NOT_YET: [&str; 3] = ["array pattern", "rest of an array pattern", "field initialiser"];

fn vm(jit: bool) -> Vm<HeapStore> {
    let vm = Vm::new(HeapStore::new(1 << 18, 0)).expect("vm");
    vm.set_jit_enabled(jit);
    sg_builtins::install(&vm).expect("builtins");
    vm.set_allow_unworded_messages(true);
    vm
}

/// The lines of the script's frames, the innermost first. `turns`: how often `run` has run and thrown before.
fn thrown(jit: bool, turns: u32, declared: &str, does: &str) -> (Vec<u32>, Vec<String>) {
    let vm = vm(jit);
    let source = format!(
        "function say() {{ throw new Error('m'); }}\n{declared}\nfunction run() {{\n  {does}\n}} for (var i = 0; i < {turns}; i++) try {{ run(); }} catch (e) {{}}\nrun();\n"
    );
    let main = sg_bytecode::compile(&source, 1 << 20).expect("compiles");
    let ended = vm.run(vm.load(&main).expect("verifies"));
    assert_eq!(ended.map(|_| ()), Err(Halt::Throw), "{does}");
    let frames = vm.take_throw_frames();
    let names = frames.iter().map(|f| format!("{} {}:{}", f.function, f.line, f.column)).collect();
    (frames.iter().map(|f| f.line).collect(), names)
}

#[test]
fn the_function_that_runs_page_code_by_an_operation_is_in_the_frames() {
    let mut lines = CHROME.lines();
    assert_eq!(lines.next(), Some("Chrome 148.0.7778.216"));
    let (mut wrong, mut cases) = (Vec::new(), 0);
    while let (Some(name), Some(declared), Some(does), Some(stack)) = (lines.next(), lines.next(), lines.next(), lines.next()) {
        cases += 1;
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
    assert_eq!(cases, 57);
    assert!(wrong.is_empty(), "{} not as expected:\n{}", wrong.len(), wrong.join("\n"));
}
