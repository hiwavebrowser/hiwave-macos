//! What `new Error().stack` says in a function that the platform calls: the page's functions only. A listener is
//! followed by the page's code that dispatched the event, and by nothing when the user's input did.
//!
//! The expected names and lines are Chrome's (CfT 148.0.7778.216, headless, recorded 2026-12-31 with this script; the
//! user's click by `Input.dispatchMouseEvent`), without what V8 puts before a method's name (`HTMLButtonElement.`)
//! and after it (`[as handleEvent]`).

use super::*;

const SCRIPT: &str = r"var out = [], b = document.getElementById('b'), o = {};
function lines(s) { return s.split('\n').slice(1).map(function (l) { return l.trim().replace(/^at (?:(.*) \()?.*?:(\d+):\d+\)?$/, '$1 $2'); }).join(', '); }
function note(name) { out.push(name + ': ' + lines(new Error('m').stack)); }
b.addEventListener('click', function listener() { note('listener'); });
b.addEventListener('click', { handleEvent: function onObject() { note('object'); } });
b.onclick = function onProperty() { note('property'); };
b.addEventListener('click', function sites() {
  (function inner() { Error.captureStackTrace(o, inner); out.push('captured: ' + lines(o.stack)); })();
  Error.prepareStackTrace = function (e, s) { return s.map(function (c) { return c.getFunctionName() + ' ' + c.getLineNumber(); }).join(', '); };
  out.push('sites: ' + new Error('m').stack); Error.prepareStackTrace = undefined;
});
b.addEventListener('click', function many() { [1].forEach(function each() { note('forEach'); }); });
function clicks() {
  b.click(); }
function dispatches() {
  b.dispatchEvent(new Event('click')); }
function outer(f) {
  f(); }
function deep(n) { if (n) return deep(n - 1);
  b.click(); }
function later() {
  setTimeout(function timer() { note('timer'); }, 0);
  queueMicrotask(function micro() { note('microtask'); }); }
";

/// What the listeners of a click say, called by `callers` ("name line, ..." with a comma before).
fn listeners(callers: &str) -> Vec<String> {
    let line = |name: &str, own: &str| format!("{name}: {own}{callers}");
    vec![
        line("listener", "note 3, listener 4"),
        line("object", "note 3, onObject 5"),
        line("property", "note 3, onProperty 6"),
        line("captured", "sites 8"),
        // A script's call site has no function name.
        line("sites", "sites 10").replace(",  1", ", null 1"),
        line("forEach", "note 3, each 12, Array.forEach, many 12"),
    ]
}

fn page() -> (DomBindings, usize) {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    let document = Document::parse_html("<html><head></head><body><button id=b>x</button></body></html>").unwrap();
    let button = document.get_element_by_id("b").unwrap().id.raw();
    b.set_document(Rc::new(document)).unwrap();
    b.set_location(&Url::parse("https://example.test/page.html").unwrap()).unwrap();
    for name in ["https://example.test/a.js", "https://example.test/b.js"] {
        b.register_script(name, name, false);
    }
    b.evaluate_named(SCRIPT, "https://example.test/a.js").unwrap();
    (b, button)
}

fn said(b: &DomBindings) -> Vec<String> {
    match b.evaluate("var all = out.join('\\n').replace(/at Array.forEach \\(<anonymous>\\)/g, 'Array.forEach'); out.length = 0; all").unwrap() {
        JsValue::String(s) => s.lines().map(str::to_owned).collect(),
        other => panic!("{other:?}"),
    }
}

/// Sorted: the place of `onclick` among the listeners is another test's.
fn sorted(mut lines: Vec<String>) -> Vec<String> {
    lines.sort();
    lines
}

#[test]
fn a_listener_s_stack_has_the_page_s_functions_only() {
    let (b, button) = page();
    // The first turns are the interpreter's, the last ones compiled code's.
    for turn in 0..20 {
        for (call, callers) in [
            ("outer(clicks);", ", clicks 14, outer 18,  1"),
            ("outer(dispatches);", ", dispatches 16, outer 18,  1"),
        ] {
            b.evaluate_named(call, "https://example.test/b.js").unwrap();
            assert_eq!(sorted(said(&b)), sorted(listeners(callers)), "turn {turn}: {call}");
        }
        b.fire_mouse_event(button, "click", &MouseEventBindingData::default()).unwrap();
        assert_eq!(sorted(said(&b)), sorted(listeners("")), "turn {turn}: the user's click");
    }
}

#[test]
fn the_embedder_s_functions_take_no_place_of_the_ten() {
    let (b, _) = page();
    for turn in 0..20 {
        b.evaluate_named("deep(20);", "https://example.test/b.js").unwrap();
        let said = said(&b);
        let listener = said.iter().find(|line| line.starts_with("listener")).expect("a listener's");
        assert_eq!(*listener, format!("listener: note 3, listener 4, deep 20{}", ", deep 19".repeat(7)), "turn {turn}");
    }
}

#[test]
fn a_task_s_stack_begins_with_its_function() {
    let (b, _) = page();
    b.evaluate_named("outer(later);", "https://example.test/b.js").unwrap();
    b.advance_timers(20, 10).unwrap();
    assert_eq!(said(&b), ["microtask: note 3, micro 23", "timer: note 3, timer 22"]);
}
