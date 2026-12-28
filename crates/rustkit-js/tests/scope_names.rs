//! End-to-end scope binding, shadowing, Unicode escape, non-BMP identifier, and diagnostic
//! parity tests verifying `boa_ast`'s AST-owned UTF-16 `AstName` against Chrome semantics.

use rustkit_js::{JsRuntime, JsValue};

fn eval_str(rt: &mut JsRuntime, src: &str) -> String {
    match rt.evaluate_script(src).unwrap_or_else(|e| panic!("unexpected error on `{src}`: {e:?}")) {
        JsValue::String(s) => s,
        other => panic!("expected string for `{src}`, got {other:?}"),
    }
}

#[test]
fn scope_bindings_shadowing_escapes_and_non_bmp_match_chrome() {
    let mut rt = JsRuntime::new().unwrap();

    // Escaped ASCII, BMP Unicode, and non-BMP astral bindings across closures, blocks, catch,
    // for-let, class, mapped arguments, and direct eval.
    let result = eval_str(
        &mut rt,
        r#"
        (function () {
            let \u0061 = 10;
            let \u03C0 = 20;
            let \u{1D49E} = 30;
            let 𐐀 = 40;

            let inner = (function () {
                let a = 1;
                let innerBlock = 0;
                {
                    let \u{61} = 2;
                    a += \u0061;
                    innerBlock = a;
                }
                return () => innerBlock + ':' + (a + π + 𝒞 + \u{10400});
            })();

            let catchVal;
            try {
                throw 7;
            } catch (\u{1D49E}) {
                catchVal = 𝒞;
            }

            let loopFns = [];
            for (let \u{1D49E} = 0; 𝒞 < 3; \u{1D49E}++) {
                loopFns.push(() => 𝒞);
            }
            let loopSum = loopFns.reduce((acc, f) => acc + f(), 0);

            function mapped(\u0061) {
                arguments[0] = 99;
                return a;
            }

            let evalRead = (function () {
                let \u{1D49E} = 55;
                return eval('\u{1D49E} + 1');
            })();

            let withEval = (function () {
                let \u{1D49E} = 100;
                let obj = { '\u{1D49E}': 77 };
                with (obj) {
                    return eval('𝒞') + ':' + \u{1D49E};
                }
            })();

            let strictFnExpr = (function () {
                'use strict';
                let f = function \u{1D49E}() {
                    try {
                        𝒞 = 1;
                        return 'mutated';
                    } catch (e) {
                        return e.name;
                    }
                };
                return f();
            })();

            return [
                a,
                inner(),
                catchVal,
                loopSum,
                mapped(1),
                evalRead,
                withEval,
                strictFnExpr,
            ].join('|');
        })()
        "#,
    );

    assert_eq!(result, "10|4:91|7|3|99|56|77:77|TypeError");
}

#[test]
fn invalid_input_and_eval_lexical_conflicts_throw_syntax_error() {
    let mut rt = JsRuntime::new().unwrap();

    for source in [
        "let \\u0061 = 1; let a = 2;",
        "let 𝒞 = 1; const \\u{1D49E} = 2;",
        "let \\uD800 = 1;",
        "let \\uDC00 = 1;",
        "let \\u{110000} = 1;",
        "let \\u0063onst = 1;",
    ] {
        let err = rt.evaluate_script(source).expect_err(&format!("expected SyntaxError for `{source}`"));
        let msg = format!("{err:?}");
        assert!(msg.contains("Syntax") || msg.contains("syntax"), "unexpected error for `{source}`: {msg}");
    }

    // Direct eval hoisting `var` over an existing lexical non-BMP binding must throw SyntaxError.
    let eval_conflict = eval_str(
        &mut rt,
        r#"
        (function () {
            let \u{1D49E} = 1;
            try {
                eval('var \u{1D49E} = 2;');
                return 'ok';
            } catch (e) {
                return e.name;
            }
        })()
        "#,
    );
    assert_eq!(eval_conflict, "SyntaxError");

    // Global lexical vs top-level eval var conflict on non-BMP identifier must also throw SyntaxError.
    rt.evaluate_script("let \\u{10400} = 1;").unwrap();
    let global_conflict = eval_str(
        &mut rt,
        r#"
        try {
            eval('var 𐐀 = 2;');
            'ok';
        } catch (e) {
            e.name;
        }
        "#,
    );
    assert_eq!(global_conflict, "SyntaxError");
}
