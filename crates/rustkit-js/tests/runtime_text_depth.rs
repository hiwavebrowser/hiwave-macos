//! Text that a running script compiles (`eval`, `Function` and its generator and async kin) shares the script's native
//! stack budget: it compiles and runs from inside calls through a built-in, and text nested deeper than any budget is a
//! catchable `RangeError`. The bound itself is `expression_depth.rs`'s.
use rustkit_js::{spawn_script_thread, JsRuntime, JsValue};

/// Name, and a function that compiles the text of an expression and gives its value or, where there is none yet, the
/// type of a method of what the new function returns.
const WAYS: &[(&str, &str)] = &[
    ("direct eval", "function (text) { return eval(text); }"),
    ("indirect eval", "function (text) { return (0, eval)(text); }"),
    ("Function", "function (text) { return Function('return ' + text)(); }"),
    ("new Function", "function (text) { return new Function('return ' + text)(); }"),
    ("a default parameter", "function (text) { return Function('a = ' + text, 'return a')(); }"),
    ("GeneratorFunction", "function (text) { return (function* () {}).constructor('yield ' + text)().next().value; }"),
    ("AsyncFunction", "function (text) { return typeof (async function () {}).constructor('return ' + text)().then; }"),
    ("AsyncGeneratorFunction", "function (text) { return typeof (async function* () {}).constructor('yield ' + text)().next; }"),
];

/// What `js` gives for each way, on a page's script thread. `js` calls the way as `way`.
fn each_way(js: &'static str) -> Vec<(&'static str, String)> {
    let run = move || {
        let mut rt = JsRuntime::new().unwrap();
        let mut answers = Vec::new();
        for &(name, way) in WAYS {
            let source = format!("(function () {{ var way = {way}; try {{ {js} }} catch (e) {{ return e.name; }} }})()");
            let got = match rt.evaluate_script(&source) {
                Ok(JsValue::String(s)) => s,
                other => format!("{other:?}"),
            };
            answers.push((name, got));
        }
        answers
    };
    spawn_script_thread("runtime-text-depth", run).unwrap().join().unwrap()
}

#[test]
fn text_compiles_inside_calls_through_a_builtin() {
    let js = "function calls(n) { return n ? [n].map(function () { return calls(n - 1); })[0] : way('((((6 * 7))))'); } \
              return String(calls(40));";
    for (name, got) in each_way(js) {
        let want = if name.starts_with("Async") { "function" } else { "42" };
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn text_nested_deeper_than_any_budget_is_a_range_error() {
    for (name, got) in each_way("way('('.repeat(100000) + '1' + ')'.repeat(100000)); return 'compiled';") {
        assert_eq!(got, "RangeError", "{name}");
    }
}

#[test]
fn the_script_goes_on_after_text_nested_too_deep() {
    let js = "var caught = ''; try { way('['.repeat(100000) + ']'.repeat(100000)); } catch (e) { caught = e.name; } \
              return caught + ',' + way('6 * 7');";
    for (name, got) in each_way(js) {
        let want = if name.starts_with("Async") { "RangeError,function" } else { "RangeError,42" };
        assert_eq!(got, want, "{name}");
    }
}
