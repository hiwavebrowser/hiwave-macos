//! BINDINGS-PARSE-ONCE. A realm build installs the bindings' own scripts
//! (`build_in`: WRAPPERS_JS, web_*.js, ~0.5 MB) in the new realm. Every
//! realm of one runtime installs the same sources, so they should be parsed
//! once per runtime: on develop cf0f9cbe each realm parsed all of them again
//! (~110 ms of a ~134 ms spare build on legion5 in release, measured
//! 2026-12-04). Runs in rustkit-bindings' lib tests.

use super::*;

fn parses(b: &DomBindings) -> u64 {
    b.runtime.shared.borrow().embedder_parses()
}

fn ev(b: &DomBindings, script: &str) -> String {
    match b.evaluate(script) {
        Ok(JsValue::String(s)) => s,
        Ok(other) => format!("{other:?}"),
        Err(e) => format!("ERROR {e}"),
    }
}

/// The first realm parses the bindings; a child realm parses the two
/// sources only a child installs; every later realm parses none (develop:
/// 44 or more for each realm).
#[test]
fn a_later_realm_in_a_runtime_parses_no_binding_source_again() {
    let parent = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    let first = parses(&parent);
    assert!(first > 10, "the first realm's build parsed {first} binding sources");
    let warm = parent.new_child().unwrap();
    let before = parses(&parent);
    let child = parent.new_child().unwrap();
    let again = parses(&parent) - before;
    assert_eq!(again, 0, "a later realm parsed {again} binding sources again (the first realm parsed {first})");
    parent.drop_child(child);
    parent.drop_child(warm);
}

/// What is shared is parsed source only: each realm runs its own copy of the
/// bindings, so what one realm's script does to them never reaches another.
#[test]
fn realms_sharing_parsed_bindings_share_no_binding_object() {
    let parent = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    parent.set_document(Rc::new(Document::parse_html("<html><body><p id=p>a</p></body></html>").unwrap())).unwrap();
    let child = parent.new_child().unwrap();
    child.set_document(Rc::new(Document::parse_html("<html><body><p id=q>b</p></body></html>").unwrap())).unwrap();
    parent.expose_window("child", &child).unwrap();
    assert_eq!(
        ev(
            &parent,
            "Element.prototype.closest = function () { return 'parent'; }; Element.prototype.__seen = 1; \
             var c = child.document.getElementById('q'); \
             [typeof child.Element.prototype.closest, c.closest('body') === child.document.body, \
              String(child.Element.prototype.__seen), child.Element === Element, \
              child.document.getElementById === document.getElementById].join('|')"
        ),
        "function|true|undefined|false|false"
    );
    parent.drop_child(child);
}
