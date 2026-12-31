//! Which code a stack takes for the page's: functions made by the constructors of `async` and generator functions, and
//! scripts of the document that the platform runs, under a function of the page.

use rustkit_js::{JsRuntime, JsValue};

const SCRIPT: &str = "var said = {};
function say(n) { said[n] = new Error('m').stack.split('\\n').slice(1).map(function (l) { return l.trim(); }); }
function maker(f) { return Object.getPrototypeOf(f).constructor; }
var kinds = [Function, maker(async function () {}), maker(function* () {}), maker(async function* () {})];
var made = kinds.map(function (Kind) { return new Kind('n', 'say(n)'); });
function calls() {
  made[0]('Function'); made[1]('AsyncFunction'); made[2]('GeneratorFunction').next(); made[3]('AsyncGeneratorFunction').next(); }
function written() { __run('function w() { say(\\'written\\'); }\\nw();'); }
for (var i = 0; i < 20; i++) { calls(); written(); }";

fn page() -> JsRuntime {
    let mut rt = JsRuntime::new().unwrap();
    rt.register_script_runner("__run").unwrap();
    rt.set_document_url("https://example.test/page.html");
    rt.register_script("s1", "https://example.test/s1.js", false);
    rt.evaluate_script_named(SCRIPT, "s1").unwrap();
    rt
}

fn text(rt: &mut JsRuntime, source: &str) -> String {
    match rt.evaluate_script(source).unwrap() {
        JsValue::String(s) => s,
        other => panic!("{other:?}"),
    }
}

/// Chrome 148.0.7778.216 has the function's frame at 3:1 of its own text, for each kind.
#[test]
fn a_function_from_text_has_its_frame() {
    let mut rt = page();
    for kind in ["Function", "AsyncFunction", "GeneratorFunction", "AsyncGeneratorFunction"] {
        let lines = text(&mut rt, &format!("said['{kind}'].join(' | ')"));
        let own = lines.split(" | ").nth(1).unwrap_or("");
        assert!(own.contains("<anonymous>:3:1"), "{kind}: {lines}");
    }
}

/// Chrome 148.0.7778.216: `w` at 1:16 and the script at 2:1.
#[test]
fn a_document_s_script_has_its_frames() {
    let mut rt = page();
    let lines = text(&mut rt, "said.written.join(' | ')");
    let lines: Vec<&str> = lines.split(" | ").collect();
    assert_eq!(lines[1..], ["at w (<anonymous>:1:16)", "at <anonymous>:2:1"], "{lines:?}");
}
