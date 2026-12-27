//! Stress tests for Striped Gorilla (`--no-default-features --features sg`) running full `DomBindings`:
//! multi-realm churn, DOM/handle GC reclamation, weak collections, large old-space card-table mutations,
//! bytes/blobs/encoding churn, and ES module graphs.
#![cfg(feature = "sg")]

use rustkit_bindings::DomBindings;
use rustkit_dom::Document;
use rustkit_js::{spawn_script_thread, FetchedModule, JsRuntime, JsValue, ModuleState};
use std::rc::Rc;

fn assert_str(actual: JsValue, expected: &str) {
    match actual {
        JsValue::String(s) if s == expected => {}
        other => panic!("expected String({expected:?}), got {other:?}"),
    }
}

#[test]
fn stress_multi_realm_churn_and_isolation() {
    spawn_script_thread("sg-stress-realms", || {
        let rt = JsRuntime::new().unwrap();
        let parent = DomBindings::new(rt).unwrap();
        let doc = Rc::new(Document::parse_html("<html><body><div id='p'>parent</div></body></html>").unwrap());
        parent.set_document(doc).unwrap();
        parent.evaluate("let parentTag = 'alive';").unwrap();

        for i in 0..15 {
            let child = parent.new_child().expect("new_child");
            let html = format!("<html><body><span id='s'>child-{i}</span></body></html>");
            child.set_document(Rc::new(Document::parse_html(&html).unwrap())).unwrap();
            assert_str(
                child.evaluate("document.getElementById('s').textContent").unwrap(),
                &format!("child-{i}"),
            );
            assert_str(
                child.evaluate("new Function('a', 'b', 'return a + b')(10, 5) + ''").unwrap(),
                "15",
            );
            assert!(parent.drop_child(child), "drop_child {i}");
        }

        assert_str(
            parent.evaluate("parentTag + ':' + document.getElementById('p').textContent").unwrap(),
            "alive:parent",
        );
    })
    .unwrap()
    .join()
    .unwrap();
}

#[test]
fn stress_dom_churn_weak_collections_and_card_table() {
    spawn_script_thread("sg-stress-dom-gc", || {
        let rt = JsRuntime::new().unwrap();
        let bindings = DomBindings::new(rt).unwrap();
        let doc = Rc::new(Document::parse_html("<html><body><div id='host'></div></body></html>").unwrap());
        bindings.set_document(doc).unwrap();

        // Build a large old-space array (> 64 slots) and repeatedly mutate young objects into it across GC cycles,
        // while churning DOM nodes, event listeners, WeakMap, and WeakRef.
        assert_str(
            bindings
                .evaluate(
                    r#"
                    var host = document.getElementById('host');
                    var big = new Array(2048);
                    var wm = new WeakMap();
                    for (var i = 0; i < 2048; i++) big[i] = { idx: i };

                    var liveClicks = 0;
                    for (var round = 0; round < 10; round++) {
                        for (var j = 0; j < 100; j++) {
                            var el = document.createElement('span');
                            el.textContent = 'n' + j;
                            wm.set(el, round * 100 + j);
                            host.appendChild(el);
                            if (j === 0) {
                                el.addEventListener('ping', function() { liveClicks++; });
                                el.dispatchEvent(new Event('ping'));
                            }
                            host.removeChild(el);
                        }
                        // Card-table write barrier: store fresh young objects into old-space `big`.
                        big[(round * 197) % 2048] = { idx: round, nested: [round, round + 1] };
                    }
                    [host.childNodes.length, liveClicks, big[(9 * 197) % 2048].idx].join('|')
                    "#,
                )
                .unwrap(),
            "0|10|9",
        );
    })
    .unwrap()
    .join()
    .unwrap();
}

#[test]
fn stress_bytes_blobs_encoding_and_modules() {
    spawn_script_thread("sg-stress-bytes-mod", || {
        let rt = JsRuntime::new().unwrap();
        let bindings = DomBindings::new(rt).unwrap();
        bindings.set_module_base("https://stress.test/index.html");

        assert_str(
            bindings
                .evaluate(
                    r#"
                    var ok = 0;
                    for (var i = 0; i < 50; i++) {
                        var s = 'hello-sg-' + i;
                        var enc = new TextEncoder().encode(s);
                        var dec = new TextDecoder().decode(enc);
                        if (dec === s && atob(btoa(s)) === s) ok++;
                    }
                    String(ok)
                    "#,
                )
                .unwrap(),
            "50",
        );

        let handle = bindings
            .begin_module(
                "https://stress.test/app.js",
                "import { a } from './a.js'; import { b } from './b.js'; globalThis.__sum = a + b;",
            )
            .unwrap();
        let reqs = bindings.take_module_requests();
        assert_eq!(reqs.len(), 2);
        for req in reqs {
            let src = if req.url.ends_with("a.js") {
                "import { c } from './c.js'; export const a = c + 10;"
            } else {
                "import { c } from './c.js'; export const b = c + 20;"
            };
            bindings.supply_module(&req, Ok(FetchedModule { final_url: req.url.clone(), source: src.into() }));
        }
        let reqs2 = bindings.take_module_requests();
        assert_eq!(reqs2.len(), 1);
        bindings.supply_module(
            &reqs2[0],
            Ok(FetchedModule { final_url: reqs2[0].url.clone(), source: "export const c = 6;".into() }),
        );
        assert_eq!(bindings.poll_module(&handle), ModuleState::Done);
        assert_str(bindings.evaluate("String(globalThis.__sum)").unwrap(), "42");
    })
    .unwrap()
    .join()
    .unwrap();
}
