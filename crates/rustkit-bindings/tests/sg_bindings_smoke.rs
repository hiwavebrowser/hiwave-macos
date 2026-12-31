//! End-to-end smoke test running real `DomBindings::new()` on Striped Gorilla.

use rustkit_bindings::DomBindings;
use rustkit_dom::Document;
use rustkit_js::{spawn_script_thread, JsRuntime, JsValue};
use std::rc::Rc;

fn assert_str(actual: JsValue, expected: &str) {
    match actual {
        JsValue::String(s) if s == expected => {}
        other => panic!("expected String({expected:?}), got {other:?}"),
    }
}

#[test]
fn real_dom_bindings_runs_end_to_end_on_striped_gorilla() {
    spawn_script_thread("sg-dom-smoke", || {
        let rt = JsRuntime::new().expect("JsRuntime::new on SG");
        let bindings = DomBindings::new(rt).expect("DomBindings::new on Striped Gorilla must succeed");
        let doc = Rc::new(Document::parse_html("<html><body></body></html>").expect("parse html"));
        bindings.set_document(doc).expect("set_document on SG");
        bindings.evaluate("var root = document.createElement('div'); root.id = 'app';").expect("createElement");
        bindings.evaluate("document.body.appendChild(root);").expect("appendChild(root)");
        bindings.evaluate("var btn = document.createElement('button'); btn.setAttribute('data-role', 'go'); btn.textContent = 'Click'; root.appendChild(btn);").expect("createElement(btn)");
        bindings.evaluate("var clicks = 0; btn.addEventListener('click', function(ev) { clicks += ev.type === 'click' ? 1 : 0; }); btn.dispatchEvent(new Event('click'));").expect("dispatchEvent");
        assert_str(
            bindings
                .evaluate(
                    "var found = document.getElementById('app').querySelector('button'); \
                     [found === btn, found.getAttribute('data-role'), found.textContent, clicks].join('|')",
                )
                .expect("getElementById + querySelector"),
            "true|go|Click|1",
        );
        assert_str(
            bindings
                .evaluate("new URL('https://example.test/a/b?x=1').pathname")
                .expect("new URL"),
            "/a/b",
        );

        // Child realm (iframe) runs its own isolated document in the same SG heap.
        let child = bindings.new_child().expect("new_child on SG");
        let child_doc = Rc::new(Document::parse_html("<html><body><p id='c'>frame</p></body></html>").unwrap());
        child.set_document(child_doc).expect("child set_document");
        assert_str(child.evaluate("document.getElementById('c').textContent").unwrap(), "frame");
        assert_str(bindings.evaluate("document.getElementById('app').id").unwrap(), "app");
        assert!(bindings.drop_child(child));
    })
    .unwrap()
    .join()
    .unwrap();
}

#[test]
fn es_modules_link_and_evaluate_on_striped_gorilla() {
    use rustkit_js::{FetchedModule, ModuleState};

    spawn_script_thread("sg-mod-smoke", || {
        let rt = JsRuntime::new().expect("JsRuntime::new on SG");
        let bindings = DomBindings::new(rt).expect("DomBindings::new on SG");
        bindings.set_module_base("https://example.test/index.html");
        let handle = bindings
            .begin_module(
                "https://example.test/main.js",
                "import { answer } from './dep.js'; globalThis.__modResult = answer * 2;",
            )
            .expect("begin_module");

        let reqs = bindings.take_module_requests();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].url, "https://example.test/dep.js");
        bindings.supply_module(
            &reqs[0],
            Ok(FetchedModule {
                final_url: "https://example.test/dep.js".into(),
                source: "export const answer = 21;".into(),
            }),
        );

        assert_eq!(bindings.poll_module(&handle), ModuleState::Done);
        assert_str(
            bindings.evaluate("String(globalThis.__modResult)").unwrap(),
            "42",
        );
    })
    .unwrap()
    .join()
    .unwrap();
}

/// Loggers and error reporters try `JSON.stringify` and read the message when it fails: each begins as Chrome 148's.
#[test]
fn the_error_for_a_value_that_contains_itself_can_be_read() {
    spawn_script_thread("sg-circle", || {
        let rt = JsRuntime::new().expect("JsRuntime::new on SG");
        let bindings = DomBindings::new(rt).expect("DomBindings::new on SG");
        let doc = Rc::new(Document::parse_html("<html><body></body></html>").expect("parse html"));
        bindings.set_document(doc).expect("set_document on SG");
        for (value, start) in [
            ("window", "'Window'\n"),
            ("(function () { var d = document.createElement('div'); d.me = d; return d; })()", "'HTMLDivElement'\n"),
            ("(function () { class Store { constructor() { this.root = this; } } return new Store(); })()", "'Store'\n    --- property 'root' closes the circle"),
        ] {
            let read = format!("var said; try {{ JSON.stringify({value}); said = 'none'; }} catch (e) {{ e.stack; said = String(e); }} said");
            let JsValue::String(said) = bindings.evaluate(&read).expect("the script goes on") else { panic!("{value}: no text") };
            let start = format!("TypeError: Converting circular structure to JSON\n    --> starting at object with constructor {start}");
            assert!(said.starts_with(&start), "{value}: {said}");
        }
    })
    .unwrap()
    .join()
    .unwrap();
}
