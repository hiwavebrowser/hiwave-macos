//! Source nested too deep to parse must fail with a catchable `RangeError`, as in Chrome, whatever the
//! nesting is made of. The parser checks its depth where an assignment expression, a unary expression or
//! a statement starts (`native_recursion.rs`); these are the shapes that recurse without passing one of
//! those (`new new new ...`, `a ** a ** ...`, a binding pattern in a declaration, `class extends class
//! extends ...`), and others that do pass one, as controls.
//!
//! Each case runs in a child process (a stack overflow aborts the process, so it cannot be caught in the
//! test itself). Expected values: Chrome for Testing 148.0.7778.216, from
//! `docs/diagnostics/2026-12-21/parse_depth_shapes_cases.mjs`.
//!
//! Run by `cargo test -p rustkit-js --test parse_depth_shapes` (the vendored suites).

use rustkit_js::{JsRuntime, JsValue};
use std::collections::BTreeMap;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CASES: &str = include_str!("../../../docs/diagnostics/2026-12-21/parse_depth_shapes_cases.json");
const CHROME: &str = include_str!("../../../docs/diagnostics/2026-12-21/parse_depth_shapes_cft148.json");

/// (case, what this engine answers) where it differs from Chrome and does not abort.
const SAFE_DIVERGENCES: &[(&str, &str)] = &[
    // `a?.b?.b...` is one flat list of links here, parsed in a loop and walked in a loop; V8 nests it
    // and throws at 200 000 links. Not a crash.
    ("optional_chain", "ok:undefined"),
];

fn child_run(body: &str) -> String {
    let mut rt = JsRuntime::new().unwrap();
    let src = format!(
        "(function () {{ try {{ return 'ok:' + String((function () {{ {body} }})()); }} \
         catch (e) {{ return 'ERR:' + e.name; }} }})()"
    );
    match rt.evaluate_script(&src) {
        Ok(JsValue::String(s)) => s,
        Ok(other) => format!("?{other:?}"),
        Err(e) => format!("UNCAUGHT:{e}"),
    }
}

/// The child half: runs the case named by PDS_CASE and prints its result.
#[test]
fn child() {
    let Ok(name) = std::env::var("PDS_CASE") else { return };
    let cases: BTreeMap<String, String> = serde_json::from_str(CASES).unwrap();
    let body = cases[&name].clone();
    // The page's script thread, with the budget a real host sets for it.
    let thread = rustkit_js::spawn_script_thread("parse-depth-case", move || child_run(&body)).unwrap();
    println!("PDS_RESULT:{}", thread.join().unwrap());
}

fn isolated(name: &str) -> String {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["child", "--exact", "--nocapture", "--test-threads=1"])
        .env("PDS_CASE", name)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break Some(s);
        }
        if start.elapsed() > Duration::from_secs(120) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut out = String::new();
    child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    match status {
        None => "TIMEOUT".to_string(),
        Some(s) => match out.lines().find_map(|l| l.split_once("PDS_RESULT:").map(|(_, r)| r)) {
            Some(r) => r.to_string(),
            None => format!("CRASH(status {s})"),
        },
    }
}

#[test]
fn no_shape_of_deep_source_kills_the_process_and_the_answers_are_chromes() {
    let cases: BTreeMap<String, String> = serde_json::from_str(CASES).unwrap();
    let want: BTreeMap<String, String> = serde_json::from_str(CHROME).unwrap();
    assert_eq!(cases.len(), want.len());
    let mut crashed = Vec::new();
    let mut differ = Vec::new();
    for (name, expected) in &want {
        let got = isolated(name);
        if got.starts_with("CRASH") || got == "TIMEOUT" {
            crashed.push(format!("{name}: {got} (chrome {expected})"));
        } else if &got != expected && !SAFE_DIVERGENCES.contains(&(name.as_str(), got.as_str())) {
            differ.push(format!("{name}: chrome {expected:?}, here {got:?}"));
        }
    }
    assert!(
        crashed.is_empty() && differ.is_empty(),
        "{} aborted or hung, {} differ:\n{}\n{}",
        crashed.len(),
        differ.len(),
        crashed.join("\n"),
        differ.join("\n")
    );
}
