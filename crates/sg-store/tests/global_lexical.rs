//! Tests for classic `<script>` top-level lexical bindings (`compile_script`):
//! sharing `let`, `const`, and `class` across scripts in a realm, strict-script `var`/`function` globals,
//! non-visibility on `globalThis` + shadowing configurable `globalThis` properties, atomic redeclaration errors,
//! TDZ (including `typeof`), `const` immutability, and per-realm isolation under GC stress=1.

use sg_bytecode::compile_script;
use sg_store::HeapStore;
use sg_vm::{intrinsic, Halt, Vm};
use std::rc::Rc;

fn compile_ok(source: &str) -> Rc<sg_bytecode::Function> {
    compile_script(source, 4 << 20).expect("compile_script")
}

fn run_script(vm: &Vm<HeapStore>, source: &str) -> Result<(), Halt> {
    let prog = vm.load(&compile_ok(source)).expect("load");
    vm.run(prog).map(|_| ())
}

fn error_name(vm: &Vm<HeapStore>) -> String {
    let cx = vm.scope();
    let e = cx.caught().unwrap();
    let n = cx.get_named(e, "name").unwrap();
    String::from_utf16_lossy(&cx.units(n))
}

#[test]
fn classic_scripts_share_top_level_let_const_class_and_enforce_spec_rules() {
    std::thread::Builder::new()
        .name("global-lexical".into())
        .stack_size(16 << 20)
        .spawn(|| {
            let vm = Vm::new(HeapStore::new(1 << 16, 1)).unwrap();
            sg_builtins::install(&vm).unwrap();

            // 1. Script 1 declares `let`, `const`, `class`, destructuring, and closure capturing them.
            run_script(
                &vm,
                "globalThis.shadowed = 'on-global';\
                 let count = 10;\
                 const PI = 3;\
                 let { a, b } = { a: 4, b: 5 };\
                 let shadowed = 'lexical';\
                 class Boxed { constructor(v) { this.v = v; } }\
                 function bump() { count += 1; return count; }",
            )
            .unwrap();

            // 2. Script 2 reads and mutates Script 1's lexical bindings, verifies they are not on globalThis,
            //    verifies strict classic script `var` is STILL on globalThis, and verifies `const` throws TypeError.
            run_script(
                &vm,
                "'use strict';\
                 var strictVar = 99;\
                 count += 5;\
                 var constErr = '';\
                 try { PI = 4; } catch (e) { constErr = e.name; }\
                 globalThis.__s2 = [\
                   count,\
                   bump(),\
                   PI,\
                   a + b,\
                   shadowed,\
                   globalThis.shadowed,\
                   'count' in globalThis,\
                   'Boxed' in globalThis,\
                   new Boxed(7).v,\
                   globalThis.strictVar,\
                   constErr\
                 ].join('|');",
            )
            .unwrap();

            {
                let cx = vm.scope();
                let s2 = cx.get_named(cx.at(intrinsic::GLOBAL), "__s2").unwrap();
                assert_eq!(
                    String::from_utf16_lossy(&cx.units(s2)),
                    "15|16|3|9|lexical|on-global|false|false|7|99|TypeError"
                );
            }

            // 3. Atomic redeclaration checks: `let fresh = 1; let count = 2;` must throw SyntaxError BEFORE `fresh` is created!
            assert_eq!(run_script(&vm, "let fresh = 1; let count = 2;"), Err(Halt::Throw));
            assert_eq!(error_name(&vm), "SyntaxError");
            // `fresh` must NOT exist after the failed redeclaration.
            run_script(&vm, "let fresh = 42; globalThis.__fresh = fresh;").unwrap();

            // `var count = 1;` clashes with existing `let count`.
            assert_eq!(run_script(&vm, "var count = 1;"), Err(Halt::Throw));
            assert_eq!(error_name(&vm), "SyntaxError");

            // `let strictVar = 1;` clashes with non-configurable `var strictVar` on globalThis.
            assert_eq!(run_script(&vm, "let strictVar = 1;"), Err(Halt::Throw));
            assert_eq!(error_name(&vm), "SyntaxError");

            // 4. TDZ: reading or `typeof` a top-level `let` before its initializer throws ReferenceError,
            //    and a failed initializer leaves it in TDZ for subsequent scripts!
            assert_eq!(run_script(&vm, "typeof tdzVar; let tdzVar = 1;"), Err(Halt::Throw));
            assert_eq!(error_name(&vm), "ReferenceError");
            assert_eq!(run_script(&vm, "typeof tdzVar;"), Err(Halt::Throw));
            assert_eq!(error_name(&vm), "ReferenceError");

            // 5. Multi-realm isolation: a child realm can declare its own `let count = 100` independently!
            let child = vm.new_realm().unwrap();
            vm.with_realm(child, || sg_builtins::install(&vm)).unwrap();
            let child_script = vm.load(&compile_ok("let count = 100; globalThis.__c = count;")).unwrap();
            vm.run_in_realm(child, child_script).unwrap();

            {
                let cx = vm.scope();
                let fresh = cx.get_named(cx.at(intrinsic::GLOBAL), "__fresh").unwrap();
                assert_eq!(cx.to_number(fresh).unwrap(), 42.0);
                let child_g = cx.realm_global(child).unwrap();
                let c = cx.get_named(child_g, "__c").unwrap();
                assert_eq!(cx.to_number(c).unwrap(), 100.0);
            }

            // Main realm's `count` is still 16!
            run_script(&vm, "globalThis.__mainCount = count;").unwrap();
            {
                let cx = vm.scope();
                let mc = cx.get_named(cx.at(intrinsic::GLOBAL), "__mainCount").unwrap();
                assert_eq!(cx.to_number(mc).unwrap(), 16.0);
            }
            vm.drop_realm(child);
        })
        .expect("spawn")
        .join()
        .expect("global_lexical panicked");
}
