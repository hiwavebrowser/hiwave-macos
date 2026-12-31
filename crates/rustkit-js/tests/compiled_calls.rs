//! Calls from hot code on a script's real thread: `console` knows where they come from, and a recursion of any kind
//! ends in a `RangeError` that the script can catch. In a turn, which has no loop limit in the app, its time ends it.
use rustkit_js::{spawn_script_thread, JsRuntime, JsValue, ScriptPosition, Watchdog};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

#[test]
fn a_turns_time_ends_compiled_calls_without_a_loop_limit() {
    // Each is called often with little to do, then without an end in sight. `left` counts the `finally` blocks run.
    const WAYS: &[(&str, &str, &str)] = &[
        ("a loop in a called function", "go(1e12)", "function f(n) { for (var i = 0; i < n; i++) {} } function go(n) { f(n); }"),
        ("calls in a loop", "go(1e12)", "function f() { return 1; } function go(n) { for (var i = 0; i < n; i++) f(); }"),
        ("calls that branch", "go(60)", "function go(n) { return n < 2 ? 1 : go(n - 1) + go(n - 2); }"),
        ("with a finally", "go(1e12)", "function f(n) { try { for (var i = 0; i < n; i++) {} } finally { left++; } } function go(n) { f(n); }"),
        ("calls that branch, with a finally", "go(60)", "function go(n) { try { if (n > 1) { go(n - 1); go(n - 2); } } finally { left++; } }"),
        ("a loop that catches", "go(1e12)", "function f(n) { for (var i = 0; i < n; i++) {} } function go(n) { for (;;) { try { f(n); } catch (e) {} if (n < 99) return; } }"),
        ("forEach", "go(1e12)", "function f(n) { for (var i = 0; i < n; i++) {} } function go(n) { [n].forEach(f); }"),
        ("forEach that branches", "go(60)", "function go(n) { if (n > 1) [n - 1, n - 2].forEach(go); }"),
        ("a getter that branches", "go(60)", "var n; var o = { get g() { var m = n; if (m > 1) { n = m - 1; o.g; n = m - 2; o.g; n = m; } return 1; } }; function go(m) { n = m; o.g; }"),
        ("a constructor", "go(1e12)", "function K(n) { for (var i = 0; i < n; i++) {} } function go(n) { new K(n); }"),
    ];
    let run = || {
        for (name, last, way) in WAYS {
            let watchdog = Watchdog::spawn();
            let stamp = watchdog.thread_stamp();
            let mut runtime = JsRuntime::new().unwrap();
            runtime.set_view_control(Some(watchdog.view_control()));
            runtime.set_loop_iteration_limits(1_000_000_000, u64::MAX);
            runtime.evaluate_script(&format!("var left = 0; {way} for (var i = 0; i < 60; i++) go(i % 5); left = 0;")).unwrap();
            let started = Instant::now();
            runtime.begin_turn(&stamp, Duration::from_millis(200));
            let ended = runtime.evaluate_script(last);
            let by_time = runtime.take_deadline_hit();
            runtime.end_turn(&stamp);
            let took = started.elapsed();
            assert!(ended.is_err() && by_time, "{name}: {ended:?}, stopped by time: {by_time}");
            assert!(took < Duration::from_secs(5), "{name}: {took:?}");
            let left = runtime.evaluate_script("left").unwrap();
            assert_eq!(matches!(left, JsValue::Number(n) if n > 0.0), name.contains("finally"), "{name}: {left:?}");
            // What runs next is not stopped.
            assert!(matches!(runtime.evaluate_script("go(3); 7"), Ok(JsValue::Number(n)) if n == 7.0), "{name}");
        }
    };
    spawn_script_thread("turns", run).unwrap().join().unwrap();
}
