//! `var()` substitution answers however deeply a page nests fallbacks or chains its custom
//! properties. At sane depths it resolves as Chrome for Testing 148.0.7778.216 does: a fallback
//! chain of unset variables ends in its innermost fallback (`green`, computed `rgb(0, 128, 0)`, at
//! every depth Chrome was asked: 1 to 2000; `tools/parity_oracle/css_nesting_depth_log.mjs`).
//! Each deep case runs on a thread with an 8 MB stack (a main thread's).
//! Runs in `cargo test -p rustkit-engine --lib`.

use super::*;

fn on_main_sized_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new().stack_size(8 << 20).spawn(f).unwrap().join().unwrap()
}

fn resolve(value: String, vars: HashMap<String, String>) -> String {
    on_main_sized_stack(move || {
        let e = Engine::new(EngineConfig::default()).expect("engine");
        e.lctx.resolve_css_variables(&value, &vars)
    })
}

fn fallback_chain(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        s.push_str(&format!("var(--unset-{i}, "));
    }
    s.push_str("green");
    s.push_str(&")".repeat(n));
    s
}

#[test]
fn a_fallback_chain_at_a_sane_depth_ends_in_its_innermost_fallback() {
    assert_eq!(resolve(fallback_chain(64), HashMap::new()), "green");
}

#[test]
fn a_deeply_nested_fallback_chain_gets_an_answer() {
    let _ = resolve(fallback_chain(100_000), HashMap::new());
}

#[test]
fn a_long_chain_of_custom_properties_gets_an_answer() {
    let chain = |n: usize| -> HashMap<String, String> {
        let mut vars: HashMap<String, String> =
            (0..n).map(|i| (format!("--v{i}"), format!("var(--v{})", i + 1))).collect();
        vars.insert(format!("--v{n}"), "green".to_string());
        vars
    };
    assert_eq!(resolve("var(--v0)".to_string(), chain(10)), "green");
    let _ = resolve("var(--v0)".to_string(), chain(100_000));
}
