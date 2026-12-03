//! GLOBAL/LEXICAL NAME RESOLUTION (overlap item 4: 3.0% of Speedometer, 16.8% of octane-zlib, 9.4%
//! of richards), HIWAVE PATCH (name-resolution): what reading a name costs, counted, not timed.
//! - A read of an outer function's variable (zlib's asm.js heap views) found that variable's
//!   environment by walking the chain from its tip twice: once to check the binding was not
//!   deleted, once for the value. Now once.
//! - A read of a global object name (`Math`, a top-level `var`) hashed the name into the realm's
//!   late-lexical table on every read once any script had a top-level `let`/`const`/`class`. Now the
//!   site remembers the answer until the global scope grows.
//!
//! The counters are the vm-stats name lookups, switched on for this process (one test in this
//! file: the counters are per process). Runs in the rustkit-js crate suite (`cargo test -p
//! rustkit-js`).

use rustkit_js::{JsRuntime, JsValue};

const N: u64 = 10_000;

#[test]
fn a_name_read_in_a_loop_finds_its_binding_without_repeating_the_lookup() {
    assert_eq!(std::env::var_os("RUSTKIT_VM_STATS"), None, "run this test without the flag in the environment");
    // SAFETY: the only test in this binary; nothing else reads the environment concurrently.
    unsafe { std::env::set_var("RUSTKIT_VM_STATS", "1") };
    let mut rt = JsRuntime::new().unwrap();
    // `outerVar` is an outer function's variable read in a closure's loop; `G` a top-level `var`
    // and `Math` a builtin, both on the global object, read with a top-level `let` in the realm.
    rt.evaluate_script(
        "let someLexical = 0;
         var G = 1;
         function makeReader() { var outerVar = 1; return function (n) { var s = 0; for (var i = 0; i < n; i++) { s = outerVar; } return s; }; }
         var readOuter = makeReader();
         function readGlobal(n) { var s = 0; for (var i = 0; i < n; i++) { s = G; } return s; }
         function readBuiltin(n) { var s; for (var i = 0; i < n; i++) { s = Math; } return 1; }
         readOuter(10); readGlobal(10); readBuiltin(10);",
    )
    .unwrap();
    let mut report = String::new();
    let mut per_read = |rt: &mut JsRuntime, name: &str| -> (f64, f64) {
        let (late0, env0) = rustkit_js::vm_stats_name_lookups();
        match rt.evaluate_script(&format!("{name}({N})")).unwrap() {
            JsValue::Number(n) if n == 1.0 => {}
            other => panic!("{name}: {other:?}"),
        }
        let (late1, env1) = rustkit_js::vm_stats_name_lookups();
        let per = ((late1 - late0) as f64 / N as f64, (env1 - env0) as f64 / N as f64);
        report.push_str(&format!("{name}: {:.2} late-lexical lookups, {:.2} environment lookups a read\n", per.0, per.1));
        per
    };
    let outer = per_read(&mut rt, "readOuter");
    let global = per_read(&mut rt, "readGlobal");
    let builtin = per_read(&mut rt, "readBuiltin");
    println!("{report}");
    // Before: 2.00 environment lookups an outer read, 1.00 late-lexical lookup a global read.
    assert!(outer.1 <= 1.01, "an outer variable's environment is found more than once a read\n{report}");
    assert!(global.0 <= 0.01, "a global var read hashes its name into the late-lexical table\n{report}");
    assert!(builtin.0 <= 0.01, "a builtin read hashes its name into the late-lexical table\n{report}");
}
