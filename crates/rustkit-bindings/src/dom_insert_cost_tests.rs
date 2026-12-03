//! What a tree insert costs (DOM-BINDING-CALL, the Census2x elements-script `build` phase: 31.6k
//! `createElement` + `appendChild`). Counted, not timed: a count cannot regress without a failing test.
//! Run by the `rustkit-bindings` unit suite (`cargo test -p rustkit-bindings --lib dom_insert_cost_tests`),
//! which the batch gate's "every crate's suite" stage runs.
use super::*;
use std::cell::Cell;

/// A fragment insert must look at the nodes it inserted, not at everything under the parent they went
/// into: repeated fragment inserts into one big parent were O(parent) each (the frame hook queried the
/// parent's whole subtree for iframes), so O(n^2) over a page's build.
#[test]
fn a_fragment_insert_into_a_big_parent_does_not_walk_the_parent() {
    let bindings = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    // Nested browsing contexts on: the page half of `<iframe>` (web_frames.js) is what hooks tree writes.
    bindings.enable_frames().unwrap();
    bindings
        .set_document(Rc::new(Document::parse_html("<html><body><div id=big></div></body></html>").unwrap()))
        .unwrap();
    let asked = Rc::new(Cell::new(0u64));
    let counter = asked.clone();
    // The stand-in matcher is asked once per node a selector query walks.
    bindings.set_selector_matcher(Rc::new(move |_node, sel, _| {
        if sel == "iframe" {
            counter.set(counter.get() + 1);
        }
        Some(false)
    }));
    bindings
        .evaluate(
            "var big = document.getElementById('big'); \
             for (var i = 0; i < 2000; i++) big.appendChild(document.createElement('span')); 'ok'",
        )
        .unwrap();
    asked.set(0);
    bindings
        .evaluate(
            "for (var j = 0; j < 50; j++) { var f = document.createDocumentFragment(); \
             f.appendChild(document.createElement('p')); big.appendChild(f); } 'ok'",
        )
        .unwrap();
    // Healthy: the 50 inserted <p> (one node each). Failing: 50 x the 2000+ nodes under #big.
    assert!(asked.get() <= 500, "50 one-node fragment inserts into a 2000-child parent walked {} nodes", asked.get());
}
