//! The engine tells its JS Intl the host's default locale as it starts, before the first page or worker realm
//! (`rustkit_bindings::set_host_intl_default_locale`; until then Intl answers `en-US`).

use super::*;

#[test]
fn starting_an_engine_sets_the_js_intl_default_to_the_hosts() {
    // A tag no host maps to: if the engine does not set the default at start, it is still here afterwards.
    assert!(rustkit_js::set_intl_default_locale("tlh"));
    let _engine = Engine::new_page(EngineConfig::default(), None, Arc::new(AtomicU64::new(0))).expect("engine");
    let mut js = rustkit_js::JsRuntime::new().unwrap();
    let got = js.evaluate_script("new Intl.ListFormat().resolvedOptions().locale").unwrap();
    assert_ne!(format!("{got:?}"), "tlh", "the engine left the default as it was");
}
