//! REALM-LEAK-FIX: a child document dropped with `drop_child` is freed by
//! the next collection (MEM-SPEEDO, docs/diagnostics/2026-11-30/mem_speedo/).
//!
//! A frame's document lives in a realm of its parent's runtime; the realm's
//! natives hold the child's DOM host, and the host holds the `Document`. So
//! the `Document` is released exactly when the realm is collected. Before
//! this fix no child realm was ever collected. Two things held each one:
//! Boa's root shape kept every realm's prototypes as keys of its
//! prototype-transition cache, and the bindings' cross-realm
//! `SHARED.eventProtos` kept every realm's `Event.prototype`.
//!
//! Runs in `cargo test -p rustkit-bindings --lib` (CI and the batch gate).

use super::*;
use std::rc::Weak;

const PARENT: &str = "<html><body><p id=p>parent</p></body></html>";
const CHILD: &str = "<html><body><div id=c>child</div><script></script></body></html>";

fn collect() {
    boa_gc::force_collect();
    boa_gc::force_collect();
}

fn parent() -> DomBindings {
    let parent = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    parent.set_document(Rc::new(Document::parse_html(PARENT).unwrap())).unwrap();
    parent
}

/// A child with a document, whose script dispatched an event in it (the
/// event machinery is what registers the realm's `Event.prototype`).
fn child_of(parent: &DomBindings) -> (DomBindings, Weak<Document>) {
    let child = parent.new_child().unwrap();
    let doc = Rc::new(Document::parse_html(CHILD).unwrap());
    let probe = Rc::downgrade(&doc);
    child.set_document(doc).unwrap();
    child
        .evaluate(
            "var c = document.getElementById('c'); var heard = 0;\
             c.addEventListener('ping', function () { heard++; });\
             c.dispatchEvent(new Event('ping')); heard;",
        )
        .unwrap();
    (child, probe)
}

#[test]
fn a_dropped_child_document_is_released() {
    let parent = parent();
    let (child, probe) = child_of(&parent);
    assert!(parent.drop_child(child));
    collect();
    assert_eq!(probe.strong_count(), 0, "the dropped child's document is still held after a collection");
}

#[test]
fn every_dropped_child_document_is_released() {
    let parent = parent();
    let probes: Vec<Weak<Document>> = (0..5)
        .map(|_| {
            let (child, probe) = child_of(&parent);
            assert!(parent.drop_child(child));
            probe
        })
        .collect();
    collect();
    let live = probes.iter().filter(|p| p.strong_count() > 0).count();
    assert_eq!(live, 0, "{live} of 5 dropped child documents are still held");
}

/// What the release must not break: an event made in a live child and
/// dispatched in the parent is still a real event there (`isRealEvent`
/// reads every live realm's `Event.prototype`), after another child was
/// dropped and collected. Chrome 148: `true:true` (an event constructed in
/// a same-origin frame, `preventDefault()` in a parent listener, then
/// `defaultPrevented` and the `dispatchEvent` result read in the parent:
/// recorded with the parity oracle's pinned binary, see the PR).
#[test]
fn a_live_childs_event_stays_real_in_the_parent_after_another_child_is_dropped() {
    let parent = parent();
    let (gone, probe) = child_of(&parent);
    assert!(parent.drop_child(gone));
    collect();
    assert_eq!(probe.strong_count(), 0);
    let (live, _) = child_of(&parent);
    parent.expose_window("child", &live).unwrap();
    let got = parent
        .evaluate(
            "var p = document.getElementById('p');\
             p.addEventListener('x', function (e) { e.preventDefault(); });\
             var ev = new child.Event('x', { cancelable: true });\
             var r = p.dispatchEvent(ev); ev.defaultPrevented + ':' + !r;",
        )
        .unwrap();
    assert!(matches!(got, JsValue::String(ref s) if s == "true:true"), "{got:?}");
}

/// The shared `eventProtos` table must not grow with every dropped frame.
/// REALM-LEAK-FIX leaves a null slot and the next realm reuses it; an
/// append-only revert would re-inflate the array across Speedometer churn
/// and keep every realm's `Event.prototype` reachable.
fn event_protos_census(b: &DomBindings) -> (usize, usize) {
    let got = b
        .host_turn(
            "var t = __rk.shared.eventProtos || [];\
             var live = 0;\
             for (var i = 0; i < t.length; i++) if (t[i] !== null) live++;\
             return t.length + ':' + live;",
            &[],
        )
        .unwrap();
    match got {
        JsValue::String(s) => {
            let (len, live) = s.split_once(':').expect("length:live");
            (len.parse().unwrap(), live.parse().unwrap())
        }
        other => panic!("eventProtos census: {other:?}"),
    }
}

#[test]
fn a_dropped_childs_event_proto_slot_is_reused() {
    let parent = parent();
    let (base_len, base_live) = event_protos_census(&parent);
    assert!(base_live >= 1, "the parent registers its own Event.prototype");

    let (first, _) = child_of(&parent);
    let (after_first_len, after_first_live) = event_protos_census(&parent);
    assert_eq!(after_first_live, base_live + 1);
    assert!(after_first_len >= after_first_live);

    assert!(parent.drop_child(first));
    let (after_drop_len, after_drop_live) = event_protos_census(&parent);
    assert_eq!(after_drop_live, base_live, "drop must clear the child's slot");
    assert_eq!(after_drop_len, after_first_len, "drop nulls the slot; it does not shrink the array");

    for _ in 0..5 {
        let (child, _) = child_of(&parent);
        assert!(parent.drop_child(child));
    }
    let (final_len, final_live) = event_protos_census(&parent);
    assert_eq!(final_live, base_live);
    assert_eq!(
        final_len, after_first_len,
        "five more drop/create cycles grew eventProtos from {after_first_len} to {final_len}"
    );
    assert_eq!(final_len, base_len.max(base_live + 1));
}

/// Replacing `Event.prototype` must not keep the realm in the shared table
/// after `drop_child`: `dropEventProto` clears only when the slot still holds
/// the prototype registered at install (`=== ownProto`).
#[test]
fn replacing_event_prototype_still_clears_the_shared_slot_on_drop() {
    let parent = parent();
    let (base_len, base_live) = event_protos_census(&parent);
    let child = parent.new_child().unwrap();
    child
        .set_document(Rc::new(Document::parse_html(CHILD).unwrap()))
        .unwrap();
    child
        .evaluate(
            "var c = document.getElementById('c'); var heard = 0;\
             c.addEventListener('ping', function () { heard++; });\
             c.dispatchEvent(new Event('ping'));\
             Event.prototype = Object.create(null);\
             heard;",
        )
        .unwrap();
    let (_, mid_live) = event_protos_census(&parent);
    assert_eq!(mid_live, base_live + 1);
    assert!(parent.drop_child(child));
    let (final_len, final_live) = event_protos_census(&parent);
    assert_eq!(final_live, base_live);
    assert_eq!(final_len, base_len.max(base_live + 1));
}
