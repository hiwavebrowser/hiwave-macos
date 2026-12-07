//! `slotchange` (DOM "signal a slot change", §4.2.2.5): a slot whose assigned
//! nodes change, or an empty slot whose fallback content changes, gets one
//! `slotchange` (bubbles, not composed) in the microtask after the script that
//! changed it, however many writes changed it. Lit-style components keep an
//! optional slot's wrapper at `display: none` until it fires; without it
//! microsoft's home page drew 564 px of its 3365 px main area
//! (MICROSOFT-MAIN-SHORT, 2026-12-07).
//!
//! Every expected string is what Chrome for Testing 148.0.7778.216 logged for
//! these tests' own steps, each step its own task, in a fresh page per test
//! (docs/diagnostics/2026-12-07/slotchange: `steps.json`, extracted from this
//! file, run by `slotchange_steps.mjs`, output `chrome-steps.json`). A log
//! line is `listener:slot name or ():assigned count`.

use super::*;

// Shadow-root queries need the engine's selector matcher, which this harness does not install
// (dom.rs `collect`), so the steps reach shadow slots through child links.

const PAGE: &str = "<html><body><div id=stage></div></body></html>";

const HELPERS: &str = r#"
var log = [];
function host(id) { var h = document.createElement('div'); h.id = id; document.getElementById('stage').appendChild(h); return h; }
function watch(root, tag) {
    root.addEventListener('slotchange', function (e) {
        log.push(tag + ':' + (e.target.name || '()') + ':' + e.target.assignedNodes().length +
            (e.bubbles ? '' : ':nobubble') + (e.composed ? ':composed' : ''));
    });
}
function take() { var s = log.join(' '); log = []; return s; }
"#;

fn bound() -> DomBindings {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(Document::parse_html(PAGE).unwrap())).unwrap();
    b.evaluate(HELPERS).unwrap();
    b
}

fn ev(b: &DomBindings, script: &str) -> String {
    match b.evaluate(script).unwrap() {
        JsValue::String(s) => s,
        other => format!("{other:?}"),
    }
}

/// Runs `script` as one task (its microtasks drain after it), then answers
/// what the listeners logged.
fn step(b: &DomBindings, script: &str) -> String {
    b.evaluate(script).unwrap();
    ev(b, "take()")
}

#[test]
fn slots_rendered_after_the_light_children_fire_once_each_and_an_empty_one_not_at_all() {
    // Lit's first render: the host's children exist, then the shadow root gets
    // a template clone holding the slots. Chrome: a:hd:1 a:():1.
    let b = bound();
    assert_eq!(
        ev(
            &b,
            "var h = host('a'); h.innerHTML = '<div slot=\"hd\">n</div><p>d</p>';\
             var r = h.attachShadow({ mode: 'open' }); watch(r, 'a');\
             var t = document.createElement('template');\
             t.innerHTML = '<div style=\"display:none\"><slot name=\"hd\"></slot></div><slot></slot><slot name=\"empty\"></slot>';\
             r.appendChild(t.content.cloneNode(true)); String(log.length)"
        ),
        "0",
        "nothing fires while the script that wrote is running"
    );
    assert_eq!(ev(&b, "take()"), "a:hd:1 a:():1");
}

#[test]
fn a_light_child_added_or_removed_fires_on_its_slot() {
    let b = bound();
    assert_eq!(
        step(
            &b,
            "var h = host('b'); var r = h.attachShadow({ mode: 'open' }); watch(r, 'b');\
             r.innerHTML = '<slot name=\"hd\"></slot>';\
             var c = document.createElement('div'); c.slot = 'hd'; h.appendChild(c);"
        ),
        "b:hd:1"
    );
    assert_eq!(step(&b, "h.removeChild(h.firstChild);"), "b:hd:0");
}

#[test]
fn several_writes_in_one_task_fire_one_event_even_when_they_cancel_out() {
    let b = bound();
    assert_eq!(
        step(
            &b,
            "var h = host('c'); var r = h.attachShadow({ mode: 'open' }); watch(r, 'c'); r.innerHTML = '<slot></slot>';\
             h.appendChild(document.createElement('i')); h.appendChild(document.createTextNode('t'));"
        ),
        "c:():2"
    );
    // Chrome signals at each write, so an insert and its removal still fire.
    assert_eq!(step(&b, "var x = document.createElement('b'); h.appendChild(x); h.removeChild(x);"), "c:():2");
    // A text node's data is not its assignment.
    assert_eq!(step(&b, "h.lastChild.data = 'zz';"), "");
}

#[test]
fn a_slot_attribute_or_a_slot_name_change_moves_the_assignment() {
    let b = bound();
    b.evaluate(
        "var h = host('d'); h.innerHTML = '<span slot=\"x\">s</span>';\
         var r = h.attachShadow({ mode: 'open' }); r.innerHTML = '<slot name=\"x\"></slot><slot name=\"y\"></slot>'; watch(r, 'd');",
    )
    .unwrap();
    assert_eq!(step(&b, ""), "d:x:1");
    assert_eq!(step(&b, "h.querySelector('span').slot = 'y';"), "d:x:0 d:y:1");
    assert_eq!(step(&b, "h.querySelector('span').setAttribute('slot', 'y');"), "", "the same value changes nothing");
    assert_eq!(step(&b, "r.firstChild.name = 'y';"), "d:y:1 d:y:0", "the first slot of a name takes it from the other");
}

#[test]
fn a_removed_slot_and_an_empty_slots_fallback_fire() {
    let b = bound();
    b.evaluate(
        "var h = host('e'); h.innerHTML = '<span slot=\"y\">s</span>';\
         var r = h.attachShadow({ mode: 'open' }); r.innerHTML = '<slot name=\"y\"></slot><slot name=\"z\"></slot>';",
    )
    .unwrap();
    ev(&b, "take()");
    assert_eq!(
        step(&b, "var s = r.firstChild; s.addEventListener('slotchange', function () { log.push('removed:' + s.assignedNodes().length); }); s.remove();"),
        "removed:0"
    );
    assert_eq!(step(&b, "watch(r, 'e'); r.lastChild.appendChild(document.createElement('u'));"), "e:z:0");
}

#[test]
fn a_slot_slotted_into_an_inner_host_fires_in_signal_order_and_bubbles_through_both_roots() {
    // Chrome: nin:():1 nin:hd:1 nout:hd:1.
    let b = bound();
    assert_eq!(
        step(
            &b,
            "var h = host('n'); var r = h.attachShadow({ mode: 'open' });\
             var inner = document.createElement('div'); var ir = inner.attachShadow({ mode: 'open' });\
             ir.innerHTML = '<slot></slot>'; watch(ir, 'nin'); r.appendChild(inner);\
             inner.innerHTML = '<slot name=\"hd\"></slot>'; watch(r, 'nout');\
             var c = document.createElement('div'); c.slot = 'hd'; h.appendChild(c);"
        ),
        "nin:():1 nin:hd:1 nout:hd:1"
    );
}

#[test]
fn replacing_a_hosts_children_with_inner_html_fires_each_changed_slot() {
    // Chrome: a:hd:1 a:():0 (hd first: its child went first).
    let b = bound();
    b.evaluate(
        "var h = host('a'); h.innerHTML = '<div slot=\"hd\">n</div><p>d</p>'; var r = h.attachShadow({ mode: 'open' });\
         r.innerHTML = '<slot name=\"hd\"></slot><slot></slot>';",
    )
    .unwrap();
    assert_eq!(step(&b, "watch(r, 'a'); h.innerHTML = '<div slot=\"hd\">m</div>';"), "a:hd:1 a:():0");
}
