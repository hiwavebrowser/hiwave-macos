//! A slice of a slice holds the original string. Each case runs in a child process.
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
fn a_slice_of_a_slice_holds_the_original_string() {
    if let Ok(step) = std::env::var(CHILD) {
        cut_a_million_times(&step);
        return;
    }
    let exe = std::env::current_exe().unwrap();
    for step in ["s.slice(1)", "s.substring(1)", "s.slice(0, -1)"] {
        let out = std::process::Command::new(&exe)
            .args(["--exact", "a_slice_of_a_slice_holds_the_original_string"])
            .env(CHILD, step)
            .output()
            .unwrap();
        assert!(out.status.success(), "{step}: {}\n{}", out.status, String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("1 passed"), "{step}: the child ran no test\n{stdout}");
    }
}
