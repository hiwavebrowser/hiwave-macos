//! What a `case` compares with is an expression: the names a function in it declares are that function's own, in a
//! script, a module, a block and a function. What the clause's statements declare belongs to the code around the `switch`.
//!
//! Taken or refused here as by Chrome for Testing 148.0.7778.216. What such programs do is in sg-engine's `EARLY_RUNS`.
#![cfg(feature = "boa")]
use boa_engine::ast::{operations::var_declared_names, scope::Scope};
use boa_engine::interner::Interner;
use boa_engine::parser::{Parser, Source};

const TAKEN: &[&str] = &[
    "let t = 1, e = 2; switch (true) { case [1].some(e => e): case (function () { var t; }): } print('ran');",
    "let t; switch (true) { case () => { var t; }: } print('ran');",
    "let t; { let t; switch (1) { case [1].some(t => t): } } print('ran');",
];

const REFUSED: &[&str] = &["let t; switch (1) { case 1: var t; } print('ran');", "let t; switch (1) { default: { var t; } } print('ran');"];

fn script(source: &str) -> bool {
    Parser::new(Source::from_bytes(source)).parse_script(&Scope::new_global(), &mut Interner::new()).is_ok()
}

fn module(source: &str) -> bool {
    Parser::new(Source::from_bytes(source)).parse_module(&Scope::new_global(), &mut Interner::new()).is_ok()
}

#[test]
fn a_function_in_a_case_keeps_its_names() {
    for source in TAKEN {
        let places = [script(source), module(source), module(&format!("export {{ t }}; {source}")), script(&format!("{{ {source} }}"))];
        assert_eq!(places, [true; 4], "{source}: as a script, a module, a module that exports, a block");
        assert!(script(&format!("function f() {{ {source} }}")), "{source}: in a function");
    }
}

#[test]
fn a_var_in_a_clause_is_the_code_s_around() {
    for source in REFUSED {
        let places = [script(source), module(source), script(&format!("{{ {source} }}")), script(&format!("function f() {{ {source} }}"))];
        assert_eq!(places, [false; 4], "{source}: as a script, a module, a block, in a function");
    }
}

#[test]
fn only_the_statements_of_a_clause_declare() {
    let mut interner = Interner::new();
    let source = "switch (true) { case (function (a) { var b; })(): var c; case (d => { var e; }): { var f; } default: var g; }";
    let (script, _) = Parser::new(Source::from_bytes(source)).parse_script_unanalyzed(&mut interner).expect("parses");
    let mut names: Vec<String> = var_declared_names(script.statements()).into_iter().map(|s| interner.resolve_expect(s).to_string()).collect();
    names.sort();
    assert_eq!(names, ["c", "f", "g"]);
}
