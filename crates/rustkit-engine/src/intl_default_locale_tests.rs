//! The engine tells its JS Intl the host's default locale as it starts, before the first page or worker realm
//! (`rustkit_bindings::set_host_intl_default_locale`; until then Intl answers `en-US`).

use super::*;
use rustkit_js::JsValue;
use std::sync::Mutex;

/// The engine's Intl default is process-wide: tests that set it take turns, and leave the host's value behind.
static TURN: Mutex<()> = Mutex::new(());

struct RestoreHostDefault;
impl Drop for RestoreHostDefault {
    fn drop(&mut self) {
        rustkit_js::set_intl_default_locale(&rustkit_common::locale::host_intl_locale());
    }
}

fn list_format_locale() -> String {
    let mut js = rustkit_js::JsRuntime::new().unwrap();
    match js.evaluate_script("new Intl.ListFormat().resolvedOptions().locale") {
        Ok(JsValue::String(s)) => s,
        other => panic!("ListFormat's locale was not a string: {other:?}"),
    }
}

#[test]
fn starting_an_engine_sets_the_js_intl_default_to_the_hosts() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let _restore = RestoreHostDefault;
    let host = rustkit_common::locale::host_intl_locale();
    // A default no start has set, and one that is not the host's: if the engine does not set the default as it starts,
    // it is still this one afterwards.
    let other = if host == "de" { "fr" } else { "de" };
    assert!(rustkit_js::set_intl_default_locale(other));
    assert_eq!(list_format_locale(), other, "the setup did not take: the probe cannot tell");

    let _engine = Engine::new_page(EngineConfig::default(), None, Arc::new(AtomicU64::new(0))).expect("engine");
    assert_eq!(list_format_locale(), host, "starting the engine left Intl's default as it was");
}
