//! Calls from hot code on a script's real thread: `console` knows where they come from, and a recursion of any kind
//! ends in a `RangeError` that the script can catch.
use rustkit_js::{spawn_script_thread, JsRuntime, JsValue, ScriptPosition};
use std::sync::{Arc, Mutex};

#[test]
fn a_console_call_has_its_place_in_hot_code() {
    let places = Arc::new(Mutex::new(Vec::new()));
    let sink = places.clone();
    let mut runtime = JsRuntime::new().unwrap();
    runtime.set_console_handler(Box::new(move |_, _, at, _| sink.lock().unwrap().push(at.cloned())));
    let script = "function say(i) {\n  console.log(i);\n}\nfunction outer(i) { say(i); }\n\
                  for (var i = 0; i < 60; i++) outer(i);\n[1].forEach(function () { outer(60); });";
    runtime.evaluate_script_named(script, "inline#1").unwrap();
    let place = Some(ScriptPosition { path: "inline#1".into(), line: 2, column: 11 });
    assert_eq!(*places.lock().unwrap(), vec![place; 61]);
}

#[test]
fn deep_recursion_ends_in_a_range_error_on_a_script_thread() {
    const WAYS: &[(&str, &str)] = &[
        ("itself", "function down() { n++; down(); }"),
        ("in turn", "function down() { n++; other(); } function other() { n++; down(); }"),
        ("a getter", "var o = { get g() { down(); return 1; } }; function down() { n++; return o.g; }"),
        ("forEach", "function down() { n++; [1].forEach(down); }"),
        ("a constructor", "function down() { n++; new K(); } function K() { down(); }"),
        ("a proxy", "var p = new Proxy({}, { get() { down(); } }); function down() { n++; p.x; }"),
        ("with many locals", "function down() { n++; var a = 1, b = 2, c = 3, d = 4, e = 5, f = 6; return down() + a + b + c + d + e + f; }"),
    ];
    let run = || {
        let mut answers = Vec::new();
        for (name, way) in WAYS {
            // Twice: with the functions as they come, and with all of them compiled.
            let js = format!(
                "(function () {{ var n = 0, said = []; {way}
                 for (var i = 0; i < 3; i++) {{ n = 0; try {{ down(); }} catch (e) {{ said.push(e.name, n > 100); }} }}
                 return said.join(); }})()"
            );
            let answer = match JsRuntime::new().unwrap().evaluate_script(&js) {
                Ok(JsValue::String(s)) => s,
                other => format!("{other:?}"),
            };
            answers.push((*name, answer));
        }
        answers
    };
    let answers = spawn_script_thread("deep-calls", run).unwrap().join().unwrap();
    for (name, answer) in answers {
        assert_eq!(answer, "RangeError,true,RangeError,true,RangeError,true", "{name}");
    }
}
