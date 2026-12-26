//! Early errors: what Chrome refuses, and what it allows right beside it, in functions that are never called. Nothing
//! runs but the last line, so an answer says only whether the source was taken.
//!
//! The code is in `early.txt`, a piece to a line: `⏎` is a line break in it, and a line that starts with `# ` names the
//! group that follows. `later.txt` has the pieces the parser still answers in another way than Chrome.
use super::*;

/// The programs of a file: each piece of code in a function `f` that nobody calls.
fn in_functions(file: &str) -> Vec<String> {
    let pieces = file.lines().filter(|line| !line.is_empty() && !line.starts_with("# "));
    pieces.map(|piece| format!("function f() {{\n{}\n}}\nprint('ran');", piece.replace('⏎', "\n"))).collect()
}

/// Those of `programs` for which `right` does not hold of the answer recorded in `list` and the source.
fn wrong(list: &'static str, programs: Vec<String>, right: fn(&str, &str) -> bool) -> Vec<String> {
    if let Ok(dir) = std::env::var("SG_CORPUS_DIR") {
        std::fs::write(format!("{dir}/{list}.json"), serde_json::to_string(&programs).expect("json")).expect("the corpus directory");
        return Vec::new();
    }
    let cases = recorded(list);
    assert_eq!(cases.len(), programs.len(), "{list}: programs were added or removed; run tools/sg/oracle/record.py {list}");
    on_script_thread(move || {
        let both = programs.into_iter().zip(cases);
        both.filter(|(source, (hash, want))| fnv64(source) != *hash || !right(want, source))
            .map(|(source, (_, want))| format!("--- chrome: {want}{source}\n"))
            .collect()
    })
}

fn none(bad: Vec<String>) {
    assert!(bad.is_empty(), "{} differ:\n{}", bad.len(), bad.concat());
}

fn fork(source: &str) -> String {
    BoaEngine::new().expect("engine").run(source).render()
}

/// What the forms the parser did not know do when they run.
const RUNS: &[&str] = &[
    "var f = of => of + 1, g = async => async * 2, h = let => let, u = using => [using], n = of => async => of + async; print(f(1), g(2), h(3), u(4).length, n(5)(6), f.length, g.name);",
    "var f = [1, 2, 3].map(of => of * of); print(f.join()); print([[1, 2], [3, 4]].map(([of, async]) => of + async).join());",
    "of: for (var i = 0; i < 3; i++) { async: for (;;) { if (i == 1) break of; continue of; } } print(i); let: { print('in'); break let; print('no'); } using: for (var j = 0; j < 2; j++) continue using; print(j);",
    "class A { async\na() { return 1; } static async\nb = 2; get\nc() { return 3; } } var a = new A(); print('async' in a, a.async, a.a(), 'async' in A, A.async, A.b, a.c);",
    "var p, q; ({ __proto__: p, __proto__: q } = { ['__proto__']: 7 }); print(p, q); print((({ __proto__: a, __proto__: b }) => a + b)({ ['__proto__']: 8 })); [{ __proto__: p, __proto__: q }] = [{}]; print(p === Object.prototype, p === q);",
    "class B { static { function a() { return 1; } function a() { return 2; } print(a()); var a; } } var l\\u0065t; for (l\\u0065t of [1, 2]); print(l\\u0065t);",
    "function k(a) { var a; { let a = 1; } function k() {} function k() {} return typeof k; } print(k()); function m() { let a = 1; { let a = 2; print(a); } return a; } print(m());",
    "function r(e) { let t; switch (true) { case [1].some(function (t) { var e; return t > 1; }): return 'no'; case [e].some(t => t === 5): t = 'yes'; } return t; } print(r(5), r(4)); { let e = 1; switch (e) { case (e => e)(1): print('in', e); } }",
    "for (var p of ['a = { __proto__: 1, __proto__: 2 }', 'a = { b = 1 }', 'a = [{ b = 1 }]', '{ b = 1 } = {}', 'a = ({ b = 1 } = {})', 'a = { __proto__: 1 }', 'a = () => { ({ b = 1 }); }']) { try { print(p, new Function(p, 'return 1').length); } catch (e) { print(p, e.name); } }",
    "let t = 1, e = 2; switch (true) { case [1].some(e => e > 1): print('no'); case [1].some(function (e) { var t = e; return t; }): print(t, e); }",
    "{ let t = 1; switch (true) { case [1].some(t => t): print('block', t); } } class S { static { let t = 1; switch (true) { case (() => { var t = true; return t; })(): print('static', t); } } }",
    "switch (true) { case (function () { var inside = true; return inside; })(): var outside = 1; } print('inside' in globalThis, 'outside' in globalThis); function g() { switch (true) { case (function () { var own = true; return own; })(): } return typeof own; } print(g());",
];

#[test]
fn what_the_parser_learned_runs_as_in_chrome() {
    let programs = || RUNS.iter().map(|&program| program.to_owned()).collect();
    none(wrong("EARLY_RUNS", programs(), |want, source| fork(source) == want));
    none(wrong("EARLY_RUNS", programs(), |want, source| SgEngine::with_stress(1).try_run(source).map_or(true, |outcome| outcome.render() == want)));
}

#[test]
fn the_fork_refuses_what_chrome_refuses() {
    none(wrong("EARLY", in_functions(include_str!("early.txt")), |want, source| fork(source) == want));
}

/// This engine shares the fork's parser. It may stop at what it has not built, but not answer in another way.
#[test]
fn early_errors_are_chromes_or_unsupported() {
    none(wrong("EARLY", in_functions(include_str!("early.txt")), |want, source| {
        SgEngine::with_stress(0).try_run(source).map_or(true, |outcome| outcome.render() == want)
    }));
}

/// A piece that comes right goes over to `early.txt`.
#[test]
fn what_is_left_for_later_is_still_wrong() {
    none(wrong("EARLY_LATER", in_functions(include_str!("later.txt")), |want, source| fork(source) != want));
}
