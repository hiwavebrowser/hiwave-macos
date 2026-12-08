//! The focus events' `relatedTarget` across shadow trees (#1771 R1 nit 2; DOM §2.9 retargets it per
//! listener). A listener outside a shadow tree must never see a node inside it, as `target` or as
//! `relatedTarget`, and a focus move inside one tree is not seen outside it at all. Every expected
//! string is what pinned Chrome 148.0.7778.216 logged for the same script on a file page (headless,
//! `--dump-dom`): one entry per listener call, `<listener> <type> <target> rel=<relatedTarget>`, from
//! capturing listeners for focus, blur, focusin and focusout on the document and on each shadow root.
//!
//! Runs in: `cargo test -p rustkit-bindings --lib focus_related_target_tests` (every crate's suite,
//! batch gate stage 1).

use super::*;

const SETUP_JS: &str = r#"
var out = [];
function n(x) { return x ? (x.id || x.localName || String(x)) : 'null'; }
function setup(mode, tag) {
  var host = document.createElement('div'); host.id = tag + 'host'; document.body.appendChild(host);
  var r = host.attachShadow({ mode: mode });
  var s1 = document.createElement('button'); s1.id = tag + 's1'; r.appendChild(s1);
  var s2 = document.createElement('button'); s2.id = tag + 's2'; r.appendChild(s2);
  return { host: host, r: r, s1: s1, s2: s2 };
}
var L = document.createElement('button'); L.id = 'L'; document.body.appendChild(L);
var L2 = document.createElement('button'); L2.id = 'L2'; document.body.appendChild(L2);
var o = setup('open', 'o'), c = setup('closed', 'c');
['focus', 'blur', 'focusin', 'focusout'].forEach(function (t) {
  document.addEventListener(t, function (e) { out.push('doc ' + t + ' ' + n(e.target) + ' rel=' + n(e.relatedTarget)); }, true);
  o.r.addEventListener(t, function (e) { out.push('oroot ' + t + ' ' + n(e.target) + ' rel=' + n(e.relatedTarget)); }, true);
  c.r.addEventListener(t, function (e) { out.push('croot ' + t + ' ' + n(e.target) + ' rel=' + n(e.relatedTarget)); }, true);
});
"#;

fn bound() -> DomBindings {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(
        Document::parse_html("<html><body></body></html>").unwrap(),
    ))
    .unwrap();
    b.evaluate(SETUP_JS).unwrap();
    b
}

/// Runs `before` (earlier focus moves, unlogged), then `<el>.focus()`, and answers what the listeners saw.
fn step(b: &DomBindings, before: &str, el: &str) -> String {
    match b
        .evaluate(&format!(
            "{{ {before}; out.length = 0; {el}.focus(); out.join(' | ') }}"
        ))
        .unwrap()
    {
        JsValue::String(s) => s,
        other => format!("{other:?}"),
    }
}

/// Chrome 148: L.
#[test]
fn the_first_focus_has_no_related_target() {
    let b = bound();
    assert_eq!(
        step(&b, "", "L"),
        "doc focus L rel=null | doc focusin L rel=null"
    );
}
/// Chrome 148: L->os1.
#[test]
fn focus_into_an_open_tree_shows_the_document_the_host_as_related_target() {
    let b = bound();
    assert_eq!(
        step(&b, "L.focus()", "o.s1"),
        "doc blur L rel=ohost | doc focusout L rel=ohost | doc focus ohost rel=L | oroot focus os1 rel=L | doc focusin ohost rel=L | oroot focusin os1 rel=L"
    );
}
/// Chrome 148: os1->os2.
#[test]
fn a_move_inside_an_open_tree_never_reaches_the_document() {
    let b = bound();
    assert_eq!(
        step(&b, "L.focus(); o.s1.focus()", "o.s2"),
        "oroot blur os1 rel=os2 | oroot focusout os1 rel=os2 | oroot focus os2 rel=os1 | oroot focusin os2 rel=os1"
    );
}
/// Chrome 148: os2->cs1.
#[test]
fn a_move_between_two_trees_shows_each_side_the_other_host() {
    let b = bound();
    assert_eq!(
        step(&b, "L.focus(); o.s1.focus(); o.s2.focus()", "c.s1"),
        "doc blur ohost rel=chost | oroot blur os2 rel=chost | doc focusout ohost rel=chost | oroot focusout os2 rel=chost | doc focus chost rel=ohost | croot focus cs1 rel=ohost | doc focusin chost rel=ohost | croot focusin cs1 rel=ohost"
    );
}
/// Chrome 148: cs1->cs2.
#[test]
fn a_move_inside_a_closed_tree_never_reaches_the_document() {
    let b = bound();
    assert_eq!(
        step(&b, "L.focus(); o.s1.focus(); o.s2.focus(); c.s1.focus()", "c.s2"),
        "croot blur cs1 rel=cs2 | croot focusout cs1 rel=cs2 | croot focus cs2 rel=cs1 | croot focusin cs2 rel=cs1"
    );
}
/// Chrome 148: cs2->L2.
#[test]
fn focus_out_of_a_closed_tree_shows_the_document_the_host() {
    let b = bound();
    assert_eq!(
        step(&b, "L.focus(); o.s1.focus(); o.s2.focus(); c.s1.focus(); c.s2.focus()", "L2"),
        "doc blur chost rel=L2 | croot blur cs2 rel=L2 | doc focusout chost rel=L2 | croot focusout cs2 rel=L2 | doc focus L2 rel=chost | doc focusin L2 rel=chost"
    );
}
