//! Functions that the compiler goes through more than once: where one pass finds that a binding may be read before its
//! declaration, or that a jump is too long, it compiles the function again, and keeps the functions inside it from the
//! first time. Those name the variables around them by number, so every pass has to number them alike.
use super::*;

/// Ten captured `var`s with a value each, and functions made before and after what asks for the second pass.
const VARS: &str = "var a = 1, b = 2, c = 3, d = 4, e = 5, f = 6, g = 7, h = 8, i = 9, j = 10;";
const ALL: &str = "[a, b, c, d, e, f, g, h, i, j].join()";

fn programs() -> Vec<String> {
    let again = [
        // A `let` in an earlier case, which a jump to a later one passes by.
        "switch (k) { case 1: { let x = 0; t = x; } case 2: b = 20; }",
        "switch (k) { case 1: let x = 0; t = x; break; case 2: t = typeof a; }",
        // Read before its declaration.
        "try { t = x; } catch (err) { t = err.name; } let x = 3;",
        "for (var n = 0; n < 2; n++) { try { t = y; } catch (err) { t = err.name; } let y = n; }",
    ];
    let mut out = Vec::new();
    for middle in again {
        let body = format!("var t, k = 2; {VARS} var all = () => {ALL}; {middle} var set = v => {{ c = v; i = -v; }}; set(33); var late = function () {{ return {ALL}; }}; return [all(), late(), {ALL}, t].join(' ');");
        out.push(format!("function one() {{ {body} }} print(one()); print(one());"));
        out.push(format!("function one() {{ 'use strict'; {body} }} print(one()); print(one());"));
        out.push(format!("var one = (p = 1, q = () => p) => {{ {body} }}; print(one()); print(one());"));
        out.push(format!("function* one() {{ {} }} var steps = one(); print(steps.next().value); print(steps.next().value);", body.replace("return [all()", "yield 0; return [all()")));
        out.push(format!("class C {{ static one() {{ {body} }} }} print(C.one()); print(C.one());"));
        out.push(format!("async function one() {{ {} }} one().then(print);", body.replace("set(33);", "await 0; set(33);")));
    }
    // Functions in blocks are `var`s of the function too.
    out.push(format!("function one(k) {{ {VARS} {{ function m() {{ return {ALL}; }} }} {{ function n() {{ return m() + '/' + j; }} }} switch (k) {{ case 1: {{ let x = 0; t = x; }} case 2: j = 11; }} var t; var o = () => [m(), n(), typeof t, {ALL}].join(' '); return o(); }} print(one(2)); print(one(1));"));
    // `var`s named as parameters beside default values, which are bindings of their own.
    out.push(format!("function one(k, a = 100, b = () => a, c = 300) {{ var a, b, c, d = 4, e = 5, f = 6, g = 7, h = 8, i = 9, j = 10, t; var all = () => [a, typeof b, c, d, e, f, g, h, i, j].join(); switch (k) {{ case 1: {{ let x = 0; t = x; }} case 2: a = 1; }} return [all(), b()].join(' '); }} print(one(2)); print(one(1));"));
    // A callback called for each of several objects, which makes one function for each.
    out.push("var made = []; [{ t: 'first', v: 1 }, { t: 'second', v: 2 }, { t: 'third', v: 3 }].forEach(o => { var a, b, c, d, e, f, g, h; let run; switch (o.t) { case 'none': { let { v: o } = 0; run = o ? 1 : 0; break; } case 'first': a = o.v, b = 'b', run = () => [a, b]; break; case 'second': c = o.v, d = 'd', e = () => d, run = () => [c, e()]; break; case 'third': f = o.v, g = 'g', h = [f], run = () => [f, g, h]; } run && made.push(run); }); print(made.map(run => JSON.stringify(run())).join());".to_owned());
    // A body longer than a short jump reaches.
    out.push(format!("function one(k) {{ {VARS} var t = 0; var all = () => {ALL}; if (k < 1) {{ {} }} j = t; var late = () => {ALL}; return [all(), late()].join(' '); }} print(one(0)); print(one(1));", "t = t + a * b; ".repeat(12_000)));
    out
}

#[test]
fn inner_functions_find_their_variables_after_a_second_pass() {
    as_chrome("SECOND_PASS", programs());
}
