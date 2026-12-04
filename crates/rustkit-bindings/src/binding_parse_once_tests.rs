//! BINDINGS-PARSE-ONCE. A realm build installs the bindings' own scripts
//! (`build_in`: WRAPPERS_JS, web_*.js, ~0.5 MB) in the new realm. Every
//! realm of one runtime installs the same sources, so only the first should
//! parse them: on develop cf0f9cbe each realm parsed all of them again
//! (~110 ms of a ~134 ms spare build on legion5 in release, measured
//! 2026-12-04). Runs in rustkit-bindings' lib tests.

use super::*;

fn parses(b: &DomBindings) -> u64 {
    b.runtime.shared.borrow().embedder_parses()
}

#[test]
fn a_second_realm_in_a_runtime_parses_no_binding_source_again() {
    let parent = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    let first = parses(&parent);
    assert!(first > 10, "the first realm's build parsed {first} binding sources");
    let child = parent.new_child().unwrap();
    let again = parses(&parent) - first;
    assert_eq!(again, 0, "the second realm parsed {again} of the first realm's {first} binding sources again");
    parent.drop_child(child);
}
