//! A `switch` statement's `default` clause is one of its clauses, and the passes over the parsed tree that collect
//! names and check labels visit it once, in its place among the others.
//!
//! `Switch::cases()` holds every clause, the `default` one too. Four passes also asked for `Switch::default()` and
//! walked that clause a second time, after the others: it was reported twice, out of source order.
#![cfg(feature = "boa")]
use boa_engine::ast::operations::{
    annex_b_function_declarations_names, check_labels, var_declared_names, var_scoped_declarations,
};
use boa_engine::ast::Script;
use boa_engine::interner::Interner;
use boa_engine::parser::{Parser, Source};

fn parse(source: &str) -> (Script, Interner) {
    let mut interner = Interner::new();
    let (script, _) = Parser::new(Source::from_bytes(source)).parse_script_unanalyzed(&mut interner).expect("parses");
    (script, interner)
}

/// `inner` in the `default` clause of a `switch`, which is in the `default` clause of another, `depth` deep.
fn nested(depth: usize, inner: &str) -> String {
    format!("{}{inner}{}", "switch (0) { default: ".repeat(depth), " }".repeat(depth))
}

fn var_scoped(source: &str) -> Vec<String> {
    let (script, interner) = parse(source);
    let declarations = var_scoped_declarations(script.statements());
    declarations.iter().flat_map(|d| d.bound_names()).map(|s| interner.resolve_expect(s).to_string()).collect()
}

fn annex_b(source: &str) -> Vec<String> {
    let (script, interner) = parse(source);
    annex_b_function_declarations_names(script.statements()).into_iter().map(|s| interner.resolve_expect(s).to_string()).collect()
}

fn var_names(source: &str) -> Vec<String> {
    let (script, interner) = parse(source);
    let mut names: Vec<String> = var_declared_names(script.statements()).into_iter().map(|s| interner.resolve_expect(s).to_string()).collect();
    names.sort();
    names
}

/// What the label check says of `source`. The parser runs the check over a whole script, so its refusal is the parse's.
fn labels(source: &str) -> Result<(), String> {
    let mut interner = Interner::new();
    match Parser::new(Source::from_bytes(source)).parse_script_unanalyzed(&mut interner) {
        Ok((script, _)) => Ok(check_labels(&script).expect("the parser checked the labels")),
        Err(e) => Err(e.to_string()),
    }
}

#[test]
fn a_var_in_a_default_clause_is_one_declaration() {
    assert_eq!(var_scoped("switch (0) { default: var x; }"), ["x"]);
    assert_eq!(var_scoped(&nested(10, "var x;")), ["x"]);
    // In the middle of the clauses: source order, and once.
    assert_eq!(var_scoped("switch (0) { case 1: var a; default: var b; case 2: var c; }"), ["a", "b", "c"]);
    assert_eq!(var_scoped("switch (0) { case 1: var a; case 2: var c; }"), ["a", "c"]);
    assert_eq!(var_scoped("switch (0) { default: switch (1) { case 1: var a; default: var b; } var c; }"), ["a", "b", "c"]);
}

#[test]
fn a_function_in_a_default_clause_is_named_once() {
    assert_eq!(annex_b("switch (0) { default: function f() {} }"), ["f"]);
    assert_eq!(annex_b(&nested(10, "function f() {}")), ["f"]);
    assert_eq!(annex_b("switch (0) { case 1: function a() {} default: function b() {} case 2: function c() {} }"), ["a", "b", "c"]);
    // A block inside the clause is looked into, and the clause's own functions follow what is inside it.
    assert_eq!(annex_b("switch (0) { case 1: { function a() {} } default: { function b() {} } function c() {} }"), ["a", "b", "c"]);
}

/// The names are a set, so a second visit never showed in them: this holds before and after.
#[test]
fn the_var_names_of_a_switch_are_those_of_every_clause() {
    assert_eq!(var_names("switch (0) { case 1: var a; default: var b; case 2: var c; }"), ["a", "b", "c"]);
    assert_eq!(var_names(&nested(10, "var x; for (var y of []) {}")), ["x", "y"]);
    assert_eq!(var_names("switch (0) { default: }"), Vec::<String>::new());
}

/// The check answers yes or no, so a second visit never showed in it either: this holds before and after.
#[test]
fn labels_are_checked_in_a_default_clause_as_in_any_other() {
    assert_eq!(labels("l: switch (0) { case 1: break l; default: break l; case 2: break; }"), Ok(()));
    assert_eq!(labels(&nested(10, "break;")), Ok(()));
    assert_eq!(labels("for (;;) { switch (0) { default: continue; } }"), Ok(()));
    assert_eq!(labels("l: for (;;) { switch (0) { case 1: break; default: continue l; } }"), Ok(()));
    assert_eq!(labels("switch (0) { default: break nope; }"), Err("undefined break target: nope at line 1, col 1".to_owned()));
    assert_eq!(labels("switch (0) { case 1: break; default: continue; }"), Err("illegal continue statement at line 1, col 1".to_owned()));
    assert_eq!(labels(&nested(10, "continue;")), Err("illegal continue statement at line 1, col 1".to_owned()));
    assert_eq!(labels("l: switch (0) { default: l: ; }"), Err("duplicate label: l at line 1, col 1".to_owned()));
}
