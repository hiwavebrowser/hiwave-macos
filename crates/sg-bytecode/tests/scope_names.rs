//! Scope binding, Unicode escape, non-BMP identifier, and diagnostic tests for AST-owned `AstName`.

use sg_bytecode::{compile, verify, CompileError};

fn compiled(source: &str) -> String {
    let f = compile(source, 1 << 20).expect("script compiles");
    assert_eq!(verify(&f), Ok(()));
    f.functions[0].to_string()
}

#[test]
fn unicode_escape_and_non_bmp_capture_in_closures() {
    // `\u0061` and `a` must resolve to the same binding; `unreferenced` stays in a register.
    let ascii_escape = compiled(
        "function f() { let \\u0061 = 1, unreferenced = 2; return () => a + \\u{61}; }",
    );
    assert!(ascii_escape.contains("NewEnv r3, r0, 1"), "{ascii_escape}");
    assert_eq!(ascii_escape.matches("StoreEnv").count(), 1, "{ascii_escape}");

    // Non-BMP astral identifier written literally vs via `\u{1D49E}` must share one binding.
    let non_bmp = compiled(
        "function f() { let \u{1D49E} = 1, other = 2; return () => \\u{1D49E}; }",
    );
    assert!(non_bmp.contains("NewEnv r3, r0, 1"), "{non_bmp}");
    assert_eq!(non_bmp.matches("StoreEnv").count(), 1, "{non_bmp}");
}

#[test]
fn shadowing_keeps_outer_binding_local_when_inner_escaped_binding_is_captured() {
    let text = compiled(
        "function f() { let a = 1; { let \\u0061 = 2; return () => a; } }",
    );
    // Only the inner block allocates an environment slot (1 slot); outer `a` is not stored in an env.
    assert_eq!(text.matches("NewEnv").count(), 1, "{text}");
    assert_eq!(text.matches("StoreEnv").count(), 1, "{text}");
}

#[test]
fn invalid_identifiers_and_duplicate_escaped_declarations_fail_with_syntax_error() {
    for source in [
        "let \\u0061 = 1; let a = 2;",
        "let \u{1D49E} = 1; const \\u{1D49E} = 2;",
        "function f() { let \\u03C0 = 1; var \u{03C0} = 2; }",
        "let \\uD800 = 1;",
        "let \\uDC00 = 1;",
        "let \\u{110000} = 1;",
        "let \\u0069f = 1;",
        "function f(\\u0061, a) { 'use strict'; }",
    ] {
        assert!(
            matches!(compile(source, 1 << 20), Err(CompileError::Syntax(_))),
            "expected SyntaxError for `{source}`, got {:?}",
            compile(source, 1 << 20).err()
        );
    }
}
