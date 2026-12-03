//! CALL-PATH (S0-2): the calls whose `this`, function and argument are pushed in one opcode
//! (`PushTwo`, `PushThree`) behave as the separate pushes did. Run by `cargo test -p rustkit-js`.

use rustkit_js::{JsRuntime, JsValue};

fn eval(code: &str) -> String {
    let mut rt = JsRuntime::new().unwrap();
    match rt.evaluate_script(code) {
        Ok(JsValue::String(s)) => s.to_string(),
        Ok(other) => format!("{other:?}"),
        Err(e) => format!("throws {e}"),
    }
}

#[test]
fn a_plain_call_has_an_undefined_this_in_strict_code_and_the_global_in_sloppy_code() {
    assert_eq!(eval("'use strict'; function f(a) { return String(this) + a; } f(1)"), "undefined1");
    assert_eq!(eval("function f(a) { return typeof this + a; } f(1)"), "object1");
}

#[test]
fn a_method_call_keeps_its_receiver() {
    assert_eq!(eval("var o = { n: 'o', m(a) { return this.n + a; } }; var x = 2; o.m(x)"), "o2");
    assert_eq!(eval("var o = { n: 'o', m() { return this.n; } }; o.m()"), "o");
    assert_eq!(eval("var o = { n: 'q', m() { return this.n; } }; String((0, o.m)())"), "undefined");
}

#[test]
fn an_identifier_argument_is_read_after_the_function_and_before_the_call() {
    // The function is read first: a missing function throws before the missing argument does.
    assert_eq!(eval("try { nofn(noarg) } catch (e) { e.message }"), "nofn is not defined");
    assert_eq!(eval("function f(a) { return a; } try { f(noarg) } catch (e) { e.message }"), "noarg is not defined");
    // A local function reassigned by the call itself: the call uses the function it read.
    assert_eq!(
        eval("function t() { var g = function (a) { return 'g' + a; }; var x = 1; function h() { g = null; return 'h'; } return (function (a) { g = h; return a; })(x) + g(x); } t()"),
        "1h"
    );
}

#[test]
fn eval_with_and_spread_calls_still_work() {
    assert_eq!(eval("var e1 = 'E'; var x = 'e'; eval(x + '1')"), "E");
    assert_eq!(eval("var o = { f(a) { return this === o; } }; with (o) { String(f(1)) } "), "true");
    assert_eq!(eval("function f(a, b) { return a + b; } var xs = [1, 2]; String(f(...xs))"), "3");
}
