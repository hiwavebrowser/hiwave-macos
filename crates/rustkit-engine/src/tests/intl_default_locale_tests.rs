//! The engine tells its JS Intl the host's default locale as it starts, before the first page or worker realm
//! (`rustkit_bindings::set_host_intl_default_locale`; until then Intl answers `en-US`).

use super::*;
use rustkit_js::JsValue;

fn list_format_locale() -> String {
    let mut js = rustkit_js::JsRuntime::new().unwrap();
    match js.evaluate_script("new Intl.ListFormat().resolvedOptions().locale") {
        Ok(JsValue::String(s)) => s,
        other => panic!("ListFormat's locale was not a string: {other:?}"),
    }
}

/// Intl's default is process-wide and every engine start sets it, so an engine another test starts would put the host's value
/// back between the lines below. The check runs in a process of its own: this test binary again, with only this test.
#[test]
fn starting_an_engine_sets_the_js_intl_default_to_the_hosts() {
    const CHILD: &str = "RUSTKIT_INTL_DEFAULT_LOCALE_CHILD";
    const NAME: &str = "intl_default_locale_tests::starting_an_engine_sets_the_js_intl_default_to_the_hosts";
    if std::env::var_os(CHILD).is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([NAME, "--exact", "--test-threads=1", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success(), "the child process failed ({:?}):\n{text}", out.status);
        assert!(text.contains("1 passed"), "the child did not run the check:\n{text}");
        return;
    }
    let host = rustkit_common::locale::host_intl_locale();
    // A default no start has set, and one that is not the host's: if the engine does not set the default as it starts,
    // it is still this one afterwards.
    let other = if host == "de" { "fr" } else { "de" };
    assert!(rustkit_js::set_intl_default_locale(other));
    assert_eq!(list_format_locale(), other, "the setup did not take: the probe cannot tell");

    let _engine = Engine::new_page(EngineConfig::default(), None, Arc::new(AtomicU64::new(0))).expect("engine");
    assert_eq!(list_format_locale(), host, "starting the engine left Intl's default as it was");
}
