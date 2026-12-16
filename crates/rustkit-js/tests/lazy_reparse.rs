//! HIWAVE PATCH (lazy-reparse): functions compiled at their first call, from their source text.
//!
//! The mode is per thread (`set_lazy_mode`), so these tests do not disturb each other. (They live here, not in
//! `boa_engine`, whose own tests are not part of the workspace.)

use boa_engine::{
    Context, Source,
    bytecompiler::{LazyCounts, lazy_counts, set_lazy_mode},
};

/// Runs `source` in a fresh context under `mode`; the script's value as text, and what the lazy compiler did.
fn run(mode: &str, source: &str) -> (String, LazyCounts) {
    set_lazy_mode(mode);
    let mut context = Context::default();
    let value = context
        .eval(Source::from_bytes(source))
        .unwrap_or_else(|e| panic!("script failed in mode {mode}: {e}"));
    let text = value
        .to_string(&mut context)
        .expect("to string")
        .to_std_string_escaped();
    (text, lazy_counts())
}

/// A program with every shape of an eligible function, and a few that must stay eager, that returns a digest of
/// what it computed. It calls everything, so every stub is resolved.
const PROGRAM: &str = r#"
var log = [];
function decl(a, b = 2, ...rest) { return a + b + rest.length; }
var expr = function (x) { return x * 2; };
var named = function fact(n) { return n <= 1 ? 1 : n * fact(n - 1); };
var arrow = (a, b) => a - b;
var arrow1 = a => a + 1;
var arrowBlock = (a) => { let t = a; return t * 3; };
var obj = {
  m(a) { return a + 10; },
  get g() { return 7; },
  set s(v) { log.push('set' + v); },
  ['comp' + 1](a) { return a; },
  nested() { return [1, 2, 3].map(x => x * this.k); },
  k: 5,
};
function outer(p) {
  var q = p + 1;
  function inner(r) { return p + q + r; }
  return inner(1) + ((z) => z + p + q)(1);
}
function closureCounter() { let n = 0; return function () { return ++n; }; }
var counter = closureCounter(); counter(); counter();
function strictFn() { 'use strict'; return (function () { return this === undefined; })(); }
function sloppyThis() { return typeof this; }
function usesArguments() { return arguments.length + arguments[0]; }
function destructure({ a, b: [c, d] }, [e] = [9]) { return a + c + d + e; }
function withLabels() { outer: for (var i = 0; i < 3; i++) { for (var j = 0; j < 3; j++) { if (j == 1) continue outer; log.push(i + ':' + j); } } return log.length; }
function tryer() { try { throw new Error('x'); } catch (e) { return e.message; } finally { log.push('f'); } }
function blockFn() { { function inBlock() { return 'b'; } } return typeof inBlock; }
function multi
(
  a,
  b
)
{
  return a *
    b;
}
function unicode(s = '𝒳𝒴') { return s.length; }
var crlf = function (a) {
  return a + 1;
};
var result = [
  decl(1), decl(1, 5, 0, 0), expr(4), named(5), arrow(5, 3), arrow1(1), arrowBlock(2),
  obj.m(1), obj.g, (obj.s = 3, log.join()), obj.comp1(8), obj.nested().join(), outer(2),
  counter(), strictFn(), sloppyThis(), usesArguments(4, 5), destructure({ a: 1, b: [2, 3] }),
  withLabels(), tryer(), blockFn(), multi(3, 4), unicode(), crlf(1),
].join('|');
result;
"#;

/// The program without stubs: the answer the others must give.
fn reference() -> String {
    let (text, counts) = run("off", PROGRAM);
    assert_eq!(counts.stubs, 0, "no stub with the flag off");
    text
}

#[test]
fn flag_off_makes_no_stub() {
    let (_, counts) = run("off", PROGRAM);
    assert_eq!(counts, LazyCounts::default());
}

#[test]
fn verify_finds_the_text_compiles_to_the_same_function() {
    let want = reference();
    let (text, counts) = run("verify", PROGRAM);
    assert_eq!(text, want, "verify runs the tree's compilation");
    assert!(counts.stubs >= 20, "the program's functions are stubs: {counts:?}");
    assert_eq!(counts.failed, 0, "every text compiled again: {counts:?}");
    assert_eq!(counts.mismatched, 0, "every text compiled to the same function: {counts:?}");
    assert!(counts.matched >= 20, "and the check ran on them: {counts:?}");
    assert_eq!(counts.matched, counts.resolved);
}

#[test]
fn reparse_runs_the_same_program() {
    let want = reference();
    let (text, counts) = run("reparse", PROGRAM);
    assert_eq!(text, want);
    assert!(counts.resolved >= 20, "the program's functions were compiled from their text: {counts:?}");
    assert_eq!(counts.failed, 0, "{counts:?}");
}

#[test]
fn a_function_that_is_never_called_is_never_compiled() {
    let (text, counts) = run(
        "reparse",
        "function a() { return 1; } function b() { return 2; } function c() { return 3; } a() + c()",
    );
    assert_eq!(text, "4");
    assert_eq!(counts.stubs, 3);
    assert_eq!(counts.resolved, 2, "b was left alone: {counts:?}");
}

#[test]
fn a_syntax_error_in_a_function_is_still_reported_at_load() {
    // The parse is not lazy: the full parse happens with the script, so an early error is not deferred to the call.
    set_lazy_mode("reparse");
    let mut context = Context::default();
    let error = context
        .eval(Source::from_bytes("function f() { return 1 +; } 1"))
        .expect_err("a parse error is reported with the script");
    assert!(error.to_string().contains("SyntaxError"), "{error}");
}

/// Each of these has a function that must stay eager, and the number of stubs it is allowed to make: the other
/// functions of the case (a declaration that holds the ineligible one, say) are stubs as usual. The answer must be
/// the flag-off answer, and no stub may fail to compile from its text.
///
/// A function wrongly made a stub would fail here: its text parsed on its own is a syntax error (a private name,
/// `new.target` or `super` with no function around it), or it is counted.
#[test]
fn ineligible_functions_get_no_stub() {
    let cases: [(&str, &str, u64); 12] = [
        ("class methods", "class A { m() { return 1; } static s() { return 2; } } new A().m() + A.s()", 0),
        ("a private name in a class method", "class B { #p = 1; get() { return this.#p; } } new B().get()", 0),
        (
            "an arrow with a private name, in a class method",
            "class C { #p = 4; get() { return (() => this.#p)(); } } new C().get()",
            0,
        ),
        ("a private name test in an arrow", "class D { #p; static has(o) { return (() => #p in o)(); } } D.has(new D())", 0),
        ("a generator", "function* g() { yield 1; } g().next().value", 0),
        ("an async function", "async function f() { return 1; } typeof f", 0),
        ("a function with a direct eval", "function e(a) { return eval('a + 1'); } e(1)", 0),
        ("a function in a with", "var o = { v: 1 }; with (o) { var w = function () { return v; }; } w()", 0),
        ("code of the Function constructor", "new Function('a', 'return (function () { return a; })()')(1)", 0),
        ("code of an eval", "eval('(function () { return 1; })()')", 0),
        // `F` is a stub; the arrow in it is not (its `new.target` is F's).
        ("an arrow that uses new.target", "function F() { return (() => new.target)(); } typeof new F()", 1),
        // `m` is a stub (a method may use `super`); the arrow in it is not.
        (
            "an arrow that uses super",
            "var base = { x: 3 }; var o = { __proto__: base, m() { return (() => super.x)(); } }; o.m()",
            1,
        ),
    ];
    for (name, source, stubs) in cases {
        let want = run("off", source).0;
        let (text, counts) = run("reparse", source);
        assert_eq!(text, want, "{name}: the answer");
        assert_eq!(counts.failed, 0, "{name}: {counts:?}");
        assert_eq!(counts.stubs, stubs, "{name}: {counts:?}");
    }
}

/// The same shapes with the ineligible part taken away are stubs: the cases above are about the part.
#[test]
fn the_eligible_shapes_next_to_them_are_stubs() {
    let cases: [(&str, &str, u64); 4] = [
        ("an arrow", "var a = () => 1; a()", 1),
        ("a function expression", "var f = function () { return 2; }; f()", 1),
        ("an object method", "var o = { m() { return 3; } }; o.m()", 1),
        ("a global declaration", "function g() { return 4; } g()", 1),
    ];
    for (name, source, stubs) in cases {
        let (text, counts) = run("reparse", source);
        assert_eq!(text, run("off", source).0, "{name}");
        assert_eq!(counts.stubs, stubs, "{name}: {counts:?}");
        assert_eq!(counts.resolved, stubs, "{name}: the call compiled it: {counts:?}");
    }
}
