//! This build's own limits.
use super::*;

/// How deep a program may nest before the parser runs out of stack is the build's, not the language's: an
/// unoptimised parser gives up many levels before the fork does. Past that point there is no answer to give.
#[test]
fn a_program_nested_deeper_than_this_build_reads_is_not_answered() {
    let bad = on_script_thread(|| {
        let mut bad = Vec::new();
        for depth in [8, 40, 100, 400] {
            let source = format!("{}print('in');{}", "(function() {".repeat(depth), "})();".repeat(depth));
            let fork = BoaEngine::new().expect("engine").run(&source).render();
            match SgEngine::new().try_run(&source) {
                Ok(outcome) if outcome.render() != fork => bad.push(format!("depth {depth}: the fork says {fork:?}, and here {:?}\n", outcome.render())),
                Ok(_) | Err(_) => {}
            }
        }
        bad
    });
    assert!(bad.is_empty(), "{}", bad.concat());
}

/// The fork ends the whole run here without an exception the program can see, so this is not compared with it:
/// recursion through native code (a getter, `valueOf`) is a `RangeError` like any other recursion.
#[test]
fn recursion_through_native_code_is_a_range_error_the_program_can_catch() {
    let got = on_script_thread(|| {
        let source = "var o = {get x() { return this.x; }}; try { o.x; } catch (e) { print(e.name); } \
            var v = {valueOf() { return v + 1; }}; try { v * 1; } catch (e) { print(e.name); } print('after');";
        [0, 1].map(|stress| SgEngine::with_stress(stress).try_run(source).map(|o| o.render()))
    });
    for got in got {
        assert_eq!(got.as_deref(), Ok("RangeError\nRangeError\nafter\n# ok\n"));
    }
}

#[test]
fn many_locals_spill_and_long_branches_are_compiled_apart() {
    let many: String = (0..400).map(|i| format!("var v{i} = {i}; ")).collect();
    let sum: String = (0..400).map(|i| format!("t += v{i}; v{i}++; ")).collect();
    let spill = format!("function f() {{ {many} var t = 0; {sum} {sum} return t + v399; }} print(f(), f());");
    let long: String = (0..12_000).map(|i| format!("x = x + {i} | 0; ")).collect();
    let far = format!("function f(x, n) {{ for (var i = 0; i < n; i++) {{ if (x < 0) {{ {long} }} else x = -x; }} return x; }} print(f(5, 3));");
    let captured: String = (0..300).map(|i| format!("let c{i} = () => c{} + 1; ", (i + 1) % 300)).collect();
    let slots = format!("function f() {{ {captured} return typeof c299; }} print(f());");
    as_chrome("LARGE", vec![spill, far, slots]);
}
