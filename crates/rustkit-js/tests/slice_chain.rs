//! A string cut many times, `s = s.slice(n)` as a tokenizer does, holds the original string directly.
//! Each case runs in a child process.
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
