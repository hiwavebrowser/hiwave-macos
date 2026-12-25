//! What a script's declarations cost before it runs (third_party/boa_engine/PATCHES.md, `declaration-lists`): the
//! names are looked up in a set, and the lists of declarations refer to the tree. Work is counted, not timed: names
//! compared, and bytes allocated.

use boa_engine::ast::{name_set::names_compared, operations::var_scoped_declarations, scope::Scope};
use boa_engine::interner::Interner;
use boa_engine::parser::Parser;
use boa_engine::{Context, Script, Source};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    static BYTES: Cell<u64> = const { Cell::new(0) };
}

struct Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let _ = BYTES.try_with(|b| b.set(b.get() + l.size() as u64));
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The names compared and the bytes allocated while `src` is parsed, compiled and run.
fn work(src: &str) -> (u64, u64) {
    let mut context = Context::default();
    let (names, bytes) = (names_compared(), BYTES.with(Cell::get));
    let script = Script::parse(Source::from_bytes(src.as_bytes()), None, &mut context).expect("parse");
    script.evaluate(&mut context).expect("run");
    (names_compared() - names, BYTES.with(Cell::get) - bytes)
}

fn functions(n: usize) -> String {
    (0..n).map(|i| format!("function f{i}() {{ return {i}; }}\n")).collect()
}

#[test]
#[cfg_attr(not(debug_assertions), ignore = "names are counted in debug builds")]
fn each_declared_function_is_looked_up_a_few_times() {
    const N: usize = 2_000;
    let f = functions(N);
    let lets: String = (0..N).map(|i| format!("let l{i};\n")).collect();
    for (what, src) in [
        ("top level", f.clone()),
        ("in a function", format!("(function () {{ {f} }})();")),
        ("in a strict function", format!("(function () {{ 'use strict'; {f} }})();")),
        ("in a direct eval", format!("(function () {{ eval({:?}); }})();", f.replace('\n', " "))),
        ("in a block beside as many `let`s", format!("(function () {{ {{ {lets} {f} }} }})();")),
        ("in a block, the `let`s outside it", format!("(function () {{ {lets} {{ {f} }} }})();")),
    ] {
        let (names, _) = work(&src);
        assert!(names > 0, "{what}: nothing counted");
        assert!(names <= 12 * N as u64, "{what}: {names} names compared for {N} functions");
    }
}

#[test]
fn a_list_of_declarations_does_not_copy_them() {
    let body = "a = b + c * 2; ".repeat(2_000);
    for src in [
        format!("function f() {{ {body} }}"),
        format!("function* f() {{ {body} }}"),
        format!("async function f() {{ {body} }}"),
        format!("async function* f() {{ {body} }}"),
        format!("x: function f() {{ {body} }}"),
        format!("var v = function () {{ {body} }};"),
        format!("for (var v = function () {{ {body} }};;) break;"),
    ] {
        let mut interner = Interner::default();
        let script = Parser::new(Source::from_bytes(src.as_bytes()))
            .parse_script(&Scope::new_global(), &mut interner)
            .expect("parse");
        let before = BYTES.with(Cell::get);
        let declarations = var_scoped_declarations(&script);
        let bytes = BYTES.with(Cell::get) - before;
        assert_eq!(declarations.len(), 1);
        assert!(bytes < 4_096, "{bytes} bytes for one declaration: {}", &src[..20]);
    }
}

#[test]
fn a_functions_body_costs_the_same_at_every_depth() {
    // The same body inside 1 and inside 11 functions, none of the outer ones doing anything else.
    let nested = |depth: usize| {
        let body = "a = b + c * 2; ".repeat(2_000);
        (0..depth).fold(body, |inner, i| format!("function g{i}() {{ {inner} }}"))
    };
    let (_, one) = work(&nested(1));
    let (_, deep) = work(&nested(11));
    assert!(deep < 2 * one, "{one} bytes for one level, {deep} for 11");
}

#[test]
fn declarations_mean_what_they_did() {
    for (src, expected) in [
        // The last of two functions with one name, also beside a `var`; the order of the global's names.
        ("function a() { return 1 } function a() { return 2 } a()", "2"),
        ("(function () { function a() { return 1 } var a; function a() { return 2 } return a() })()", "2"),
        ("function z1() {} function y1() {} function z1() {} var x1; Object.keys(this).join()", "y1,z1,x1"),
        ("(function () { function arguments() {} return typeof arguments })()", "function"),
        ("(function () { let arguments = 5; return arguments })(1)", "5"),
        // Functions in blocks: hoisted, unless a `let` of the block around them or the function has the name.
        ("(function () { { function f() { return 3 } } return f() })()", "3"),
        ("(function () { { let f = 1; { function f() {} } } return typeof f })()", "undefined"),
        ("(function () { let f = 1; { function f() {} } return typeof f })()", "number"),
        ("(function (f) { { function f() {} } return typeof f })(1)", "number"),
        ("(function () { switch (1) { case 1: function s() { return 4 } } return s() })()", "4"),
        ("(function () { switch (1) { case 0: let s; case 1: { function s() {} } } return typeof s })()", "undefined"),
        ("(function () { return eval('function e() { return 1 } function e() { return 2 } var e; e()') })()", "2"),
        // A `var` with an initializer that declares its own names, and a pattern.
        ("(function () { var { p, q: [r] } = { p: 1, q: [2] }, s = function () { var p = 9; return p }; return [p, r, s()].join() })()", "1,2,9"),
    ] {
        let value = Context::default().eval(Source::from_bytes(src.as_bytes())).expect(src);
        assert_eq!(value.display().to_string().trim_matches('"'), expected, "{src}");
    }
}
