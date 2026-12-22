//! A tokenizer cuts its input from the front, `s = s.slice(n)`, once per token. Each string so made
//! must hold the original's memory directly, not the string it was cut from: a chain of a million
//! strings, each holding the one before, is freed one inside the other and overflows the native stack.
//! The work runs in a child process, since that overflow ends the process.
//!
//! Runs in: `cargo test -p rustkit-js --test slice_chain`.

use rustkit_js::JsRuntime;

const CHILD: &str = "RUSTKIT_SLICE_CHAIN_CHILD";

fn cut_a_million_times(step: &str) {
    let mut rt = JsRuntime::new().unwrap();
    rt.evaluate_script(&format!(
        "(function () {{ var s = 'x'.repeat(1000001), n = 0; while (s.length > 1) {{ s = {step}; n++; }} \
         if (n !== 1000000) throw new Error('cut ' + n + ' times'); s = null; }})()"
    ))
    .unwrap();
}

#[test]
fn a_string_cut_a_million_times_is_freed_without_recursion() {
    if let Ok(step) = std::env::var(CHILD) {
        cut_a_million_times(&step);
        return;
    }
    let exe = std::env::current_exe().unwrap();
    for step in ["s.slice(1)", "s.substring(1)", "s.slice(0, -1)"] {
        let out = std::process::Command::new(&exe)
            .args(["--exact", "a_string_cut_a_million_times_is_freed_without_recursion"])
            .env(CHILD, step)
            .output()
            .unwrap();
        assert!(out.status.success(), "{step}: {}\n{}", out.status, String::from_utf8_lossy(&out.stderr));
    }
}
