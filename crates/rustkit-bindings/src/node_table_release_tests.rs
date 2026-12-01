//! DOM-NODE-TABLE: a node removed from the document, that nothing holds, is
//! freed (MEM-SPEEDO, docs/diagnostics/2026-11-30/mem_speedo/).
//!
//! Before this fix the document's node table kept every node the document
//! ever made: 1000 list items added by `innerHTML` and cleared again left
//! 5000 nodes behind, every round. In three Speedometer TodoMVC workloads that
//! was 396k nodes, 138 MB, the largest item of the live heap.
//!
//! The guards are what freeing must not break, each Chrome for Testing
//! 148.0.7778.216's answer (tools/parity_oracle/node_table_release_log.mjs):
//! a removed node script holds stays usable; a listener and an expando on a
//! node of a detached subtree script holds through its root survive a
//! collection and the subtree's reinsertion (jQuery's `detach`); an expando on
//! a connected element survives after script lets go of its wrapper.
//!
//! Runs in `cargo test -p rustkit-bindings --lib` (CI and the batch gate).

use super::*;

/// What a turn's end does (the engine's `sweep_nodes`), then a collection, then the next entry
/// point's release of what the collection freed.
fn turn_end_and_collect(b: &DomBindings) {
    b.sweep_nodes();
    boa_gc::force_collect();
    boa_gc::force_collect();
    b.evaluate("1").unwrap();
}

fn page() -> (DomBindings, Rc<Document>) {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    let doc = Rc::new(Document::parse_html("<html><body><ul id=l></ul></body></html>").unwrap());
    b.set_document(doc.clone()).unwrap();
    (b, doc)
}

fn text(b: &DomBindings, script: &str) -> String {
    match b.evaluate(script).unwrap() {
        JsValue::String(s) => s,
        other => panic!("{other:?}"),
    }
}

const FILL: &str = "var l = document.getElementById('l'), h = '';\
  for (var i = 0; i < 1000; i++) h += '<li><input type=checkbox><label>item ' + i + '</label><button></button></li>';\
  l.innerHTML = h; l.innerHTML = ''; 1";

#[test]
fn nodes_removed_by_inner_html_are_freed() {
    let (b, doc) = page();
    let start = doc.live_node_count();
    let mut counts = Vec::new();
    for _ in 0..5 {
        b.evaluate(FILL).unwrap();
        turn_end_and_collect(&b);
        counts.push(doc.live_node_count());
    }
    // 1000 items of 5 nodes each, five times: 25000 were made. What is left
    // is the page's own nodes and at most one round's slack.
    assert!(
        counts.iter().all(|&n| n <= start + 50),
        "the node table grows with nodes nothing holds: {start} at the start, then {counts:?}"
    );
}

#[test]
fn a_removed_node_script_holds_stays_usable() {
    let (b, _doc) = page();
    let got = text(
        &b,
        "var l = document.getElementById('l'); l.innerHTML = '<li id=a><b>kept</b> text</li><li>other</li>';\
         window.held = l.firstChild; l.innerHTML = ''; 'ok'",
    );
    assert_eq!(got, "ok");
    turn_end_and_collect(&b);
    assert_eq!(
        text(&b, "var l = document.getElementById('l'); var t = held.textContent + '|' + held.firstChild.tagName;\
                  l.appendChild(held); t + '|' + l.children.length + '|' + (document.getElementById('a') === held)"),
        "kept text|B|1|true"
    );
}

#[test]
fn a_detached_subtrees_listeners_and_expandos_survive_its_reinsertion() {
    let (b, _doc) = page();
    b.evaluate(
        "var l = document.getElementById('l'); l.innerHTML = '<li><button>go</button></li>';\
         var btn = l.querySelector('button'); window.clicks = 0;\
         btn.addEventListener('click', function () { clicks++; }); btn.mark = 'm';\
         btn = null; window.detached = l; l.remove(); 1",
    )
    .unwrap();
    turn_end_and_collect(&b);
    assert_eq!(
        text(&b, "document.body.appendChild(detached); var b2 = detached.querySelector('button');\
                  b2.click(); clicks + '|' + b2.mark"),
        "1|m"
    );
}

#[test]
fn a_connected_elements_expando_survives_a_collection() {
    let (b, _doc) = page();
    b.evaluate("document.getElementById('l').note = 'n'; 1").unwrap();
    turn_end_and_collect(&b);
    assert_eq!(text(&b, "String(document.getElementById('l').note)"), "n");
}
