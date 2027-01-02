//! Modules: what they import and export, the order they run in, and what ends them.
//!
//! The programs are in `modules.txt`, `namespaces.txt` and, made at random, in the two `_generated.txt`: a line `==== <what it is about>`
//! before each, then its files, each after a line `//// <name>`. The first one is loaded.
use super::*;
use sg_vm::{Halt, Vm};
use std::sync::{atomic::AtomicU64, Arc};

fn programs(text: &str) -> Vec<String> {
    text.split("==== ").skip(1).map(|program| program.split_once('\n').expect("a line of its own").1.to_owned()).collect()
}

fn files(program: &str) -> Vec<(&str, &str)> {
    program.split("//// ").skip(1).map(|file| file.split_once('\n').expect("a name")).collect()
}

/// As `as_chrome`, for programs of several files.
fn modules_as_chrome(list: &'static str, programs: Vec<String>) {
    if let Ok(dir) = std::env::var("SG_CORPUS_DIR") {
        std::fs::write(format!("{dir}/{list}.json"), serde_json::to_string(&programs).expect("json")).expect("the corpus directory");
        return;
    }
    let cases = recorded(list);
    assert_eq!(cases.len(), programs.len(), "{list}: programs were added or removed; run tools/sg/oracle/record.py {list}");
    let bad = on_script_thread(move || {
        let mut bad = Vec::new();
        for (source, (hash, want)) in programs.iter().zip(cases) {
            assert_eq!(fnv64(source), hash, "changed since it was recorded; run tools/sg/oracle/record.py {list}\n{source}");
            for (name, text) in files(source) {
                let first = format!("{:?}", sg_bytecode::compile_module(text, 1 << 20));
                if (0..3).any(|_| format!("{:?}", sg_bytecode::compile_module(text, 1 << 20)) != first) {
                    bad.push(format!("--- {name} compiled twice is not the same code\n{source}\n"));
                }
            }
            for stress in [0, 1] {
                let model = in_simple_store(stress).try_run_modules(&files(source));
                let browsers = in_browsers_store(stress * NOW_AND_THEN).try_run_modules(&files(source));
                let compiled = (MACHINE_CODE && stress == 0)
                    .then(|| in_browsers_store(0).compiling_at_first_call().try_run_modules(&files(source)));
                let all = [("Model", Some(model)), ("HeapStore", Some(browsers)), ("HeapStore, compiled at the first call", compiled)];
                for (store, got) in all.into_iter().filter_map(|(store, got)| Some((store, got?))) {
                    if got.as_ref() != Ok(&want) {
                        bad.push(format!("--- {store}, stress {stress}\n{source}\n--- chrome\n{want}--- sg\n{got:?}\n"));
                    }
                }
            }
        }
        bad
    });
    assert!(bad.is_empty(), "{list}: {} differ; the first of them:\n{}", bad.len(), bad.iter().take(6).cloned().collect::<String>());
}

#[test]
fn modules_answer_as_chrome_does() {
    modules_as_chrome("MODULES", programs(include_str!("modules.txt")));
}

#[test]
fn modules_made_at_random_answer_as_chrome_does() {
    modules_as_chrome("MODULES_GENERATED", programs(include_str!("modules_generated.txt")));
}

#[test]
fn namespace_objects_answer_as_chrome_does() {
    modules_as_chrome("NAMESPACES", programs(include_str!("namespaces.txt")));
}

#[test]
fn namespaces_of_modules_made_at_random_answer_as_chrome_does() {
    modules_as_chrome("NAMESPACES_GENERATED", programs(include_str!("namespaces_generated.txt")));
}

/// More imports, exports and variables than registers, and than one byte counts.
#[test]
fn a_module_with_many_names() {
    let each = |f: fn(usize) -> String| (0..700).map(f).collect::<String>();
    let main = each(|i| format!("import {{x{i}, set{i} as s{i}}} from './a.js'; "))
        + &each(|i| format!("let y{i} = x{i}; s{i}(x{i} + 1); if (x{i} !== y{i} + 1) print('wrong', {i}); "))
        + "print(x0, x699, y699, (() => x300 + y300)());";
    let other = each(|i| format!("export let x{i} = {i}; export function set{i}(v) {{ x{i} = v; }} "));
    let got = on_script_thread(move || SgEngine::with_stress(0).try_run_modules(&[("m.js", &main), ("a.js", &other)]));
    assert_eq!(got.as_deref(), Ok("1 700 699 601\n# ok\n"));
}

/// Direct `eval` in a module compiles cleanly (standalone `sg-engine` leaves global `eval` as not-built;
/// full execution is verified in `rustkit-js/tests/direct_eval.rs`).
#[test]
fn direct_eval_in_modules_compiles_without_compiler_stop() {
    let cases = [
        "//// m.js\nimport {a, run} from './a.js'; run(); print(a);\n//// a.js\nexport let a = 1; export function run() { eval('a = 2'); }",
        "//// m.js\nimport {a} from './a.js'; print(a);\n//// a.js\nexport let a = 1; eval('a = 2');",
    ];
    on_script_thread(move || {
        for program in cases {
            for stress in [0, 1] {
                assert_eq!(
                    SgEngine::with_stress(stress).try_run_modules(&files(program)),
                    Err("a built-in that is not there yet".to_owned()),
                    "{program}"
                );
            }
        }
    });
}

/// Exported and top-level `async function`, `function*`, and `async function*` declarations in modules.
#[test]
fn exported_async_and_generator_declarations_run() {
    let program = "\
//// m.js
import defAsync, { namedAsync, gen, asyncGen, localCheck } from './a.js';
import defGen from './b.js';
import defAsyncGen from './c.js';
let out = [
    ...gen(),
    ...defGen(),
    ...localCheck(),
];
Promise.all([
    defAsync(),
    namedAsync(),
    (async () => { let xs = []; for await (const v of asyncGen()) xs.push(v); return xs.join(','); })(),
    (async () => { let xs = []; for await (const v of defAsyncGen()) xs.push(v); return xs.join(','); })(),
]).then(res => print(out.join(','), res.join('|')));
//// a.js
export default async function () { return await Promise.resolve('da'); }
export async function namedAsync() { return await Promise.resolve('na'); }
export function* gen() { yield 1; yield 2; }
export async function* asyncGen() { yield await Promise.resolve(3); yield 4; }
function* localGen() { yield 9; }
async function localAsync() { return 10; }
export function localCheck() { return [...localGen(), typeof localAsync]; }
//// b.js
export default function* () { yield 5; yield 6; }
//// c.js
export default async function* () { yield await Promise.resolve(7); yield 8; }
";
    on_script_thread(move || {
        for stress in [0, 1] {
            assert_eq!(
                SgEngine::with_stress(stress).try_run_modules(&files(program)).as_deref(),
                Ok("1,2,5,6,9,function da|na|3,4|7,8\n# ok\n")
            );
        }
    });
}

/// What must stop, for what it lacks, instead of answering.
#[test]
fn what_modules_lack_stops_the_program() {
    let cases = [
        ("//// m.js\nimport source a from './a.js'; print(a);\n//// a.js\n1", "import source"),
    ];
    on_script_thread(move || {
        for (program, why) in cases {
            for stress in [0, 1] {
                assert_eq!(SgEngine::with_stress(stress).try_run_modules(&files(program)), Err(why.to_owned()), "{program}");
            }
        }
        for program in ["//// m.js\nimport.meta.resolve('./a.js');", "//// m.js\nimport('./m.js');"] {
            let got = SgEngine::with_stress(0).try_run_modules(&files(program));
            assert!(got.is_err(), "{program}: {got:?}");
        }
    });
}

#[test]
fn import_attributes_and_shadow_realm_work() {
    on_script_thread(|| {
        let src = r#"
            var r = new ShadowRealm();
            print(r.evaluate("1 + 2"));
            var add = r.evaluate("(a, b) => a + b");
            print(typeof add, add(10, 32));
            try { r.evaluate("({})"); print("bad"); } catch (e) { print(e instanceof TypeError); }
            try { r.evaluate("let ="); print("bad"); } catch (e) { print(e instanceof SyntaxError); }
        "#;
        assert_eq!(
            SgEngine::with_stress(0).try_run(src).map(|o| o.render()).as_deref(),
            Ok("3\nfunction 42\ntrue\ntrue\n# ok\n")
        );
        let mod_src = "//// m.js\nimport a from './a.js' with {type: 'json'}; print(a);\n//// a.js\nexport default 7;";
        assert_eq!(SgEngine::with_stress(0).try_run_modules(&files(mod_src)).as_deref(), Ok("7\n# ok\n"));
    });
}

/// A module that was stopped has not run, and nothing may take it for one that has: not a second evaluation, and not
/// a module that needs it.
#[test]
fn a_module_stopped_by_the_interrupt_word_stays_stopped() {
    on_script_thread(|| {
        let mut vm = Vm::new(Model::new(1 << 17, 0)).unwrap();
        assert!(sg_builtins::install(&vm).is_ok());
        let add = |vm: &Vm<Model>, source: &str| vm.add_module(sg_bytecode::compile_module(source, 1 << 20).expect("compiles"), "").expect("verifies");
        let long = add(&vm, "import './b.js'; export let n = 0; globalThis.runs = (globalThis.runs || 0) + 1; for (;;) n++;");
        let cycle = add(&vm, "import './a.js'; globalThis.b = 1;");
        let user = add(&vm, "import {n} from './a.js'; globalThis.user = n;");
        vm.set_module(long, 0, cycle);
        vm.set_module(cycle, 0, long);
        vm.set_module(user, 0, long);
        assert_eq!(vm.link(user), Ok(()));
        let word = Arc::new(AtomicU64::new(7));
        vm.set_interrupt(word.clone(), 7);
        assert_eq!(vm.evaluate(user), Err(Halt::Interrupted));
        word.store(0, std::sync::atomic::Ordering::Relaxed);
        for module in [user, long, cycle] {
            assert_eq!(vm.evaluate(module), Err(Halt::Interrupted));
        }
        let check = vm.load(&sg_bytecode::compile("print(runs, b, typeof user);", 1 << 20).expect("compiles")).expect("verifies");
        assert!(vm.run(check).is_ok());
        assert_eq!(vm.output(), ["1 1 undefined"]);
    });
}

#[test]
fn top_level_await_in_modules_matches_spec() {
    let cases = [
        // Basic TLA + live exported binding read by parent after settlement.
        (
            "//// m.js\nimport { x } from './a.js'; print('m:' + x);\n//// a.js\nexport let x = 0; x = await Promise.resolve(42);",
            "m:42\n# ok\n",
        ),
        // Parallel sibling TLA ordering: a1, b1 start before either resumes, then a2, b2, then main.
        (
            "//// m.js\nimport './a.js'; import './b.js'; globalThis.log.push('m'); print(globalThis.log.join());\n//// a.js\nglobalThis.log = globalThis.log || []; globalThis.log.push('a1'); await Promise.resolve(); globalThis.log.push('a2');\n//// b.js\nglobalThis.log = globalThis.log || []; globalThis.log.push('b1'); await Promise.resolve(); globalThis.log.push('b2');",
            "a1,b1,a2,b2,m\n# ok\n",
        ),
        // Diamond async dependency: leaf runs once, a runs before b, then m.
        (
            "//// m.js\nimport { a } from './a.js'; import { b } from './b.js'; print(globalThis.log.join(), a, b);\n//// a.js\nimport { v } from './leaf.js'; globalThis.log.push('a'); export const a = v + 1;\n//// b.js\nimport { v } from './leaf.js'; globalThis.log.push('b'); export const b = v + 2;\n//// leaf.js\nglobalThis.log = ['l1']; export const v = await Promise.resolve(10); globalThis.log.push('l2');",
            "l1,l2,a,b 11 12\n# ok\n",
        ),
        // Rejection in TLA dependency skips parent and propagates throw.
        (
            "//// m.js\nimport './bad.js'; print('unreachable');\n//// bad.js\nawait Promise.resolve(); throw new TypeError('tla-boom');",
            "# throw TypeError: tla-boom\n",
        ),
        // Top-level `for await` and `await using` in a module.
        (
            "//// m.js\nconst log = []; async function* g() { yield 1; yield 2; } { await using r = { async [Symbol.asyncDispose]() { await Promise.resolve(); log.push('disp'); } }; for await (const x of g()) log.push(x); } print(log.join());",
            "1,2,disp\n# ok\n",
        ),
        // Cyclic module with TLA dependency.
        (
            "//// m.js\nimport { bVal } from './b.js'; export const mVal = 'm'; print(bVal, mVal);\n//// b.js\nimport './m.js'; export const bVal = await Promise.resolve('b');",
            "b m\n# ok\n",
        ),
    ];
    on_script_thread(move || {
        for (program, expected) in cases {
            for stress in [0, 1] {
                assert_eq!(
                    SgEngine::with_stress(stress).try_run_modules(&files(program)).as_deref(),
                    Ok(expected),
                    "{program}"
                );
            }
        }
    });
}
