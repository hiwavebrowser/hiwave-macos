//! Shared tests for parse-once embedder caching (`P1-7`), work units, and Console namespace methods (`P2-4`).

use rustkit_js::{work_units, JsRuntime, LogLevel};
use std::sync::{Arc, Mutex};

#[test]
fn install_scripts_parse_once_across_realms_and_work_units_advance() {
    let mut rt = JsRuntime::new().unwrap();
    let p0 = rt.embedder_parses();
    let t0 = rt.total_parses();
    let u0 = work_units();

    rt.install_script("globalThis.__installed = 1;").unwrap();
    rt.install_with_host("__rk.__hostInstalled = 2;").unwrap();
    let p1 = rt.embedder_parses();
    let t1 = rt.total_parses();
    assert_eq!(p1 - p0, 2, "first install must parse both scripts");
    assert!(t1 >= t0 + 2, "total_parses must include install parses");
    assert!(rt.kept_parses() >= 2, "shared install scripts must be kept");

    // Second realm reuses the cached parsed scripts without re-parsing!
    let child = rt.create_realm().unwrap();
    let main = rt.enter_realm(child);
    rt.install_script("globalThis.__installed = 1;").unwrap();
    rt.install_with_host("__rk.__hostInstalled = 2;").unwrap();
    assert_eq!(rt.embedder_parses(), p1, "second realm must not re-parse shared install scripts");
    rt.enter_realm(main);
    rt.drop_realm(child);

    // Work units advance monotonically across loops and function calls.
    rt.evaluate_script("function f(n) { var s = 0; for (var i = 0; i < n; i++) s += i; return s; } f(200);").unwrap();
    let u1 = work_units();
    assert!(u1.wrapping_sub(u0) >= 200, "work_units delta too small: {}", u1.wrapping_sub(u0));
}

#[test]
fn console_assert_count_time_table_group_and_trace() {
    let mut rt = JsRuntime::new().unwrap();
    let logs: Arc<Mutex<Vec<(LogLevel, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = logs.clone();
    rt.set_console_handler(Arc::new(move |level, msg: &str, _, _| {
        sink.lock().unwrap().push((level, msg.to_owned()));
    }));

    rt.evaluate_script(
        r#"
        console.assert(true, "should not appear");
        console.assert(false, "broken");
        console.count("hits");
        console.count("hits");
        console.countReset("hits");
        console.count("hits");
        console.countReset("missing");
        console.time("t");
        console.timeLog("t", "mid");
        console.timeEnd("t");
        console.timeEnd("t");
        console.table("row");
        console.group("grp");
        console.trace("here");
        "#,
    )
    .unwrap();
    rt.flush_console();

    let entries = logs.lock().unwrap();
    assert!(entries.iter().any(|(l, m)| matches!(l, LogLevel::Error) && m.contains("Assertion failed: broken")), "{entries:?}");
    assert!(!entries.iter().any(|(_, m)| m.contains("should not appear")), "{entries:?}");
    assert!(entries.iter().any(|(l, m)| matches!(l, LogLevel::Info) && m == "hits: 1"), "{entries:?}");
    assert!(entries.iter().any(|(l, m)| matches!(l, LogLevel::Info) && m == "hits: 2"), "{entries:?}");
    assert!(entries.iter().any(|(l, m)| matches!(l, LogLevel::Warn) && m.contains("Count for 'missing'")), "{entries:?}");
    assert!(entries.iter().any(|(l, m)| matches!(l, LogLevel::Info) && m.starts_with("t: ") && m.contains("mid")), "{entries:?}");
    assert!(entries.iter().any(|(l, m)| matches!(l, LogLevel::Warn) && m.contains("Timer 't' does not exist")), "{entries:?}");
    assert!(entries.iter().any(|(l, m)| matches!(l, LogLevel::Log) && m == "row"), "{entries:?}");
    assert!(entries.iter().any(|(l, m)| matches!(l, LogLevel::Log) && m == "grp"), "{entries:?}");
    assert!(entries.iter().any(|(l, m)| matches!(l, LogLevel::Log) && m == "here"), "{entries:?}");
}
