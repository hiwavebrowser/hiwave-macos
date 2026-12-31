//! Where an uncaught exception is reported to have come from: its message, and its frames innermost first, against
//! Chrome for Testing 148.0.7778.216 (`docs/diagnostics/2026-12-30/js_error_positions/`: `cases.mjs` has these
//! sources, `record.mjs` wrote `cft148.json`). Runs in `cargo test -p rustkit-js`.

use rustkit_js::{ErrorReport, JsRuntime};

const CHROME: &str = include_str!("../../../docs/diagnostics/2026-12-30/js_error_positions/cft148.json");

const CASES: [(&str, &str); 35] = [
    ("read_null", "var a = 1;\nfunction boom() {\n  null.x;\n}\nboom();\n"),
    ("read_variable", "var settings = null;\n  settings.theme;\n"),
    ("read_chain", "var a = { b: {} };\n  a.b.c.d;\n"),
    ("read_computed", "var a = { b: {} };\n  a.c[0];\n"),
    ("read_computed_name", "var a = {}, k = 'zz';\n  a.c[k + 'y'];\n"),
    ("read_in_expression", "var a = {};\nvar y = 1 + a.b.c + 2;\n"),
    ("read_two_lines", "var a = {};\na\n  .b\n  .c;\n"),
    ("read_undefined", "undefined.boom;"),
    ("write_null", "var n = null;\n  n.x = 1;\n"),
    ("write_computed", "var n = null;\n  n[0] = 1;\n"),
    ("write_compound", "var n = null;\n  n.x += 1;\n"),
    ("update_null", "var n = null;\n  n.x++;\n"),
    ("delete_null", "var n = null;\n  delete n.x;\n"),
    ("destructure_null", "var n = null;\n  var { x } = n;\n"),
    ("call_missing", "var box = {};\nfunction go() {\n    box.missing(1);\n}\ngo();\n"),
    ("call_missing_deep", "var o = { box: {} };\n  o.box.missing(1);\n"),
    ("call_on_undefined", "var o = {};\n  o.box.missing(1);\n"),
    ("call_undeclared", "undefinedFunctionSECRET();\n"),
    ("call_void", "(void 0)();\n"),
    ("call_number", "var n = 5;\n  n();\n"),
    ("call_computed", "var o = {}, k = 'q';\n  o[k](1);\n"),
    ("new_missing", "var o = {};\n  new o.Thing(1);\n"),
    ("read_undeclared", "  undefinedName;\n"),
    (
        "object_keys_null",
        "function three() { return Object.keys(null); }\nfunction two() { return three(); }\nfunction one() { return two(); }\none();\n",
    ),
    ("in_operator", "  'a' in 5;\n"),
    ("instanceof_operator", "  ({}) instanceof 5;\n"),
    ("const_write", "const c = 1;\n  c = 2;\n"),
    ("for_of_number", "  for (var x of 5) {}\n"),
    ("getter_throws", "var o = { get x() { throw new Error('g'); } };\n  o.x;\n"),
    (
        "deep",
        "function outer() {\n  middle();\n}\nfunction middle() {\n  inner();\n}\nfunction inner() {\n  null.deep;\n}\nouter();\n",
    ),
    ("made_then_thrown", "var e = new TypeError('page text'); e.name = 'SECRET_NAME'; throw e;\n"),
    ("made_in_a_function", "function make() {\n  return new Error('made');\n}\nvar e = make();\n  throw e;\n"),
    ("throw_symbol", "throw Symbol('SECRET_SYM');\n"),
    ("throw_number", "throw 42;\n"),
    ("computed_name", "var o = { ['a b']() { null.deep; } };\no['a b']();\n"),
];

/// Where this engine says less than Chrome: what it says instead.
const OWN_WORDS: [(&str, &str); 3] = [
    ("destructure_null", "Cannot read properties of null (reading 'x')"),
    ("in_operator", "Cannot use 'in' operator to search in a value that is not an object"),
    ("for_of_number", "The value is not iterable"),
];

fn report(name: &str, source: &str) -> ErrorReport {
    let mut js = JsRuntime::new().unwrap();
    js.set_error_reports(true, true);
    let path = format!("/{name}.js");
    js.register_script(&path, &path, false);
    js.evaluate_script_named(source, &path).expect_err(name);
    let mut reports = js.take_error_reports();
    assert_eq!(reports.len(), 1, "{name}: {reports:?}");
    reports.remove(0)
}

/// `function path:line:column` for each frame, as the recording has them.
fn frames(report: &ErrorReport) -> Vec<String> {
    let name = |i: usize| report.functions.get(i).and_then(|f| f.as_deref()).unwrap_or("");
    report.frames.iter().enumerate().map(|(i, at)| format!("{} {}:{}:{}", name(i), at.path, at.line, at.column)).collect()
}

#[test]
fn an_uncaught_exception_is_placed_where_chrome_places_it() {
    let chrome: serde_json::Value = serde_json::from_str(CHROME).unwrap();
    assert_eq!(chrome["chrome"], "148.0.7778.216");
    let mut wrong = Vec::new();
    for (name, source) in CASES {
        let uncaught = &chrome["cases"][name]["uncaught"][0];
        let mut want: Vec<String> = serde_json::from_value(uncaught["at"].clone()).unwrap();
        if name == "computed_name" {
            // A method whose name is worked out has none in a stack here.
            assert_eq!(want[0], "a b /computed_name.js:1:28");
            want[0] = " /computed_name.js:1:28".to_string();
        }
        let report = report(name, source);
        let got = frames(&report);
        if got != want || !report.located {
            wrong.push(format!("{name}: Chrome {want:?}, here {got:?} (located {})", report.located));
        }
        // Chrome's `description` is the stack: the text is its first line, under the name the class has.
        let first = uncaught["description"].as_str().unwrap().lines().next().unwrap();
        let own = OWN_WORDS.iter().find(|(case, _)| *case == name);
        if let Some((_, words)) = own {
            if report.message.as_deref() != Some(*words) {
                wrong.push(format!("{name}: known to say {words:?}, here {:?}", report.message));
            }
        } else if name != "made_then_thrown" && !first.ends_with(report.message.as_deref().unwrap_or("")) {
            wrong.push(format!("{name}: Chrome {first:?}, here {:?}", report.message));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The frames are the engine's own note of where the error was made: a page that writes `stack` moves nothing.
#[test]
fn a_stack_the_page_wrote_is_not_read() {
    for write in ["e.stack = 'Error\\n    at fake (/other.js:7:7)';", "Object.defineProperty(e, 'stack', { get() { return 'at /other.js:7:7'; } });"] {
        let report = report("page_stack", &format!("var e = new Error('m');\n{write}\n  throw e;\n"));
        assert!(report.frames.iter().all(|at| at.path == "/page_stack.js"), "{write}: {report:?}");
    }
    // A name with a line break cannot pass for a frame.
    let report = report("page_name", "var o = { ['a\\n    at fake (/other.js:7:7)']() { throw new Error('m'); } };\nfor (var k in o) o[k]();\n");
    assert!(report.frames.iter().all(|at| at.path == "/page_name.js"), "{report:?}");
    // Nor a message.
    let report = self::report("page_message", "throw new Error('m\\n    at fake (/other.js:7:7)');\n");
    assert_eq!(frames(&report), [" /page_message.js:1:7"], "{report:?}");
}

/// A `DOMException` has its name and its message from getters, and a report runs none.
#[test]
fn a_report_says_what_a_dom_exception_is() {
    let report = report("dom_exception", "function f() {\n  throw new DOMException('page text', 'AbortError');\n}\nf();\n");
    assert_eq!((report.name, report.message.as_deref()), (Some("AbortError"), Some("page text")));
    assert_eq!(report.frames.first().map(|at| at.line), Some(2));
}
