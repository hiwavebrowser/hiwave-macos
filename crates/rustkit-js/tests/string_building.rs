//! Building a string in a loop copies a few times its length, whatever the shape of the loop: counted
//! in bytes, so the budget does not depend on the machine. A build that copies the string at every
//! step copies n * n / 2 bytes. The counters are read once per process, so this is the only test in its
//! binary and sets them first.
//!
//! Runs in: `cargo test -p rustkit-js --test string_building`.

use rustkit_js::{string_join_bytes, JsRuntime};

const N: u64 = 100_000;

/// Each body builds a string of at least N code units; its last value is one the test can check.
const CASES: &[(&str, &str, u64)] = &[
    ("append", "var s = ''; for (var i = 0; i < N; i++) s += 'x'; return s.length;", N),
    ("append and read", "var s = '', c = 0; for (var i = 0; i < N; i++) { s += 'x'; c += s.charCodeAt(s.length - 1) === 120 ? 1 : 0; } return c;", N),
    ("prepend", "var s = ''; for (var i = 0; i < N; i++) s = 'x' + s; return s.length;", N),
    ("wrap", "var s = ''; for (var i = 0; i < N; i++) s = '<' + s + '>'; return s.indexOf('>');", N),
    ("template", "var s = ''; for (var i = 0; i < N; i++) s = `${s}x`; return s.length;", N),
    ("template around", "var s = ''; for (var i = 0; i < N; i++) s = `<${s}>`; return s.lastIndexOf('<') + 1;", N),
    ("concat()", "var s = ''; for (var i = 0; i < N; i++) s = s.concat('x'); return s.length;", N),
    ("a nested function", "var s = ''; function put(c) { s += c; } for (var i = 0; i < N; i++) put('x'); return s.length;", N),
    ("a property", "var o = { s: '' }; for (var i = 0; i < N; i++) o.s += 'x'; return o.s.length;", N),
    ("three pieces", "var s = ''; for (var i = 0; i < N; i++) s = s + '<' + 'b' + '>'; return s.length;", 3 * N),
    ("UTF-16", "var s = '\\u03b1'; for (var i = 1; i < N; i++) s += 'x'; return s.length;", N),
    ("UTF-16 halfway", "var s = ''; for (var i = 0; i < N; i++) s += i === N / 2 ? '\\u03b1' : 'x'; return s.length;", N),
    ("numbers", "var s = ''; for (var i = 0; i < N; i++) s += 7; return s.length;", N),
];

#[test]
fn building_a_string_in_a_loop_copies_a_few_times_its_length() {
    assert_eq!(std::env::var_os("RUSTKIT_WORK_COUNTERS"), None, "run this test without the flag in the environment");
    // SAFETY: the only test in this binary; nothing else reads the environment concurrently.
    unsafe { std::env::set_var("RUSTKIT_WORK_COUNTERS", "1") };
    let mut rt = JsRuntime::new().unwrap();
    rt.evaluate_script(&format!("var N = {N};")).unwrap();
    let mut over = Vec::new();
    for (name, body, expected) in CASES {
        let before = string_join_bytes().expect("counting is on").0;
        // The script throws, and evaluate_script fails, if the built string is wrong.
        rt.evaluate_script(&format!(
            "(function () {{ var r = (function () {{ {body} }})(); if (r !== {expected}) throw new Error('got ' + r); }})()"
        ))
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let copied = string_join_bytes().unwrap().0 - before;
        // The longest text built is 3 N bytes (or 2 N, as UTF-16): six times that and the short start.
        if copied > 18 * N + 100_000 {
            over.push(format!("{name}: {copied} bytes"));
        }
    }
    assert!(over.is_empty(), "over the budget of {} bytes:\n{}", 18 * N + 100_000, over.join("\n"));
}
