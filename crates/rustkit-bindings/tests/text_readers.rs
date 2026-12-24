//! The readers of lengths, colours, transform lists, names and header values in the web APIs: their answers beside
//! Chrome for Testing 148.0.7778.216, and the work they do. Work is counted, not timed: the bytecode operations, the
//! matcher's steps and the bytes allocated. One test: the operations are counted from the first runtime of a process on.

use rustkit_bindings::{DomBindings, LifecycleTarget};
use rustkit_dom::Document;
use rustkit_js::{bytecode_ops, regexp_polls, JsRuntime, JsValue};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::rc::Rc;

thread_local! {
    static BYTES: Cell<u64> = const { Cell::new(0) };
}

struct Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let _ = BYTES.try_with(|b| b.set(b.get() + l.size() as u64));
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

const PAGE: &str = "<!doctype html><head><style id=y>a{color:red}</style></head><body><div id=d>x</div>\
    <svg id=s width=100 height=100><g id=g><rect id=r width=10 height=10 /></g></svg></body>";

fn page(html: &str) -> DomBindings {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(Document::parse_html(html).unwrap())).unwrap();
    b.set_location(&url::Url::parse("https://site.test/page").unwrap()).unwrap();
    b.enable_net_bridge().unwrap();
    b
}

fn text(b: &DomBindings, js: &str) -> String {
    match b.evaluate(js) {
        Ok(JsValue::String(s)) => s,
        other => format!("{other:?}"),
    }
}

/// `js` as a function body with `N` a length and `sp(k)` that many spaces: its work, as (steps, bytes).
fn work(html: &str, js: &str, n: usize) -> (u64, u64) {
    let b = page(&html.replace("SPACES", &" ".repeat(n)));
    let (ops, polls, bytes) = (bytecode_ops().unwrap(), regexp_polls(), BYTES.with(Cell::get));
    let script = format!("(function () {{ var N = {n}; function sp(k) {{ return ' '.repeat(k); }} try {{ {js} }} catch (e) {{}} }})()");
    b.evaluate(&script).unwrap();
    if html.contains("SPACES") {
        b.fire_lifecycle_event(LifecycleTarget::Window, "load").unwrap();
    }
    b.run_timers(100, 100).unwrap();
    let steps = bytecode_ops().unwrap().wrapping_sub(ops) + 4096 * (regexp_polls() - polls);
    (steps, BYTES.with(Cell::get) - bytes)
}

/// Chrome 148's answers.
const ANSWERS: [(&str, &str); 14] = [
    (
        "var k = y.sheet.cssRules[0]; ['b/* x', 'b /*', '/* x', 'b/* x */', 'b/**/c', 'b/**/ c', 'b/**/.c', 'b /* a */ c', '.b/*/', '.b/*/*/', 'b/* x /* y'] \
         .map(function (t) { k.selectorText = 'a'; k.selectorText = t; return k.selectorText; }).join('|')",
        "b|b|a|b|a|b c|b.c|b c|.b|.b|b",
    ),
    (
        "['1px', '1.px', '1.5px', '.5px', '+1px', '-1px', '1e2px', '1e+2px', '1.e2px', '1', '0', '1.5.5px', 'px', '.px', '1em2'] \
         .map(function (t) { return +CSS.supports('inline-size', t); }).join('')",
        "101110110010000",
    ),
    (
        "['(display:block) and (color:red)', '(display:block)  and  (color:red)', '(display:block)\\nor\\t(x:y)', \
          '(display:block) and(color:red)', '(display:block) AND (color:red)', '(display:block)   ', '(display:block) x', '(display:block)  x (color:red)', \
          '(display:block) and', '(display:block) and (color:red) or (x:y)', '(display:block) or  or (color:red)'] \
         .map(function (t) { return +CSS.supports(t); }).join('')",
        "11101100000",
    ),
    (
        "['red!important', 'red ! important', 'red !IMPORTANT', 'red !importantx'].map(function (t) { \
           y.sheet.insertRule('b{color:' + t + '}', 1); var p = y.sheet.cssRules[1].style.getPropertyPriority('color'); y.sheet.deleteRule(1); return p; }).join('|')",
        "important|important|important|",
    ),
    (
        "['red!important', 'red \\n ! important', 'blue'].map(function (t) { d.setAttribute('style', 'color:' + t); \
           return d.style.color + ' ' + d.style.getPropertyPriority('color'); }).join('|')",
        "red important|red important|blue ",
    ),
    (
        "['matrix(1 0 0 1 5 6)', 'matrix (1,0,0,1,5,6)', 'translate(1)scale(2)', 'translate(1', 'translate()', 'skewX(5)skewY(6)', ' translate( 1 , 2 ) '] \
         .map(function (t) { g.setAttribute('transform', t); var l = g.transform.baseVal, a = []; \
           for (var i = 0; i < l.numberOfItems; i++) { var m = l.getItem(i); a.push([m.type, m.matrix.a, m.matrix.e, m.matrix.f].join(' ')); } return a.join(',') || '-'; }).join('|')",
        "1 1 5 6|1 1 5 6|2 1 1 0,3 2 0 0|-|-|5 1 0 0,6 1 0 0|2 1 1 2",
    ),
    (
        "['5', '5.', '.5', '5px', '5.px', '+5', '-5', '1e1', '1.e1', '1e1em', '5e', '5x', '5..', '5.5.5', '1in'] \
         .map(function (t) { r.setAttribute('x', t); return r.getBBox().x; }).join(' ')",
        "5 0 0.5 5 0 5 -5 10 0 160 0 0 0 0 96",
    ),
    (
        "['translate(1px, 2px)', 'matrix(1,2,3,4,5,6)', '', 'none'].map(function (t) { var m = new DOMMatrix(t); return [m.a, m.b, m.e, m.f].join(' '); }).join('|')",
        "1 0 1 2|1 2 5 6|1 0 0 0|1 0 0 0",
    ),
    (
        "['1px', '5%', '-1px', '1px 2px', '1.px', '--1px', '1..5px'].map(function (t) { try { return new IntersectionObserver(function () {}, { rootMargin: t }).rootMargin; } catch (e) { return e.name; } }).join('|')",
        "1px 1px 1px 1px|5% 5% 5% 5%|-1px -1px -1px -1px|1px 2px 1px 2px|SyntaxError|SyntaxError|SyntaxError",
    ),
    (
        "['a-b', 'a-', 'a--', 'ab', '-a', 'A-b', 'a-B', 'a-\\u00b7', 'a.b-c', 'annotation-xml', 'a b-c', 'a-b\\n', '1-a'] \
         .map(function (t) { try { customElements.define(t, class extends HTMLElement {}); return 1; } catch (e) { return 0; } }).join('')",
        "1110000110000",
    ),
    (
        "[' x ', '\\t x\\t', '\\n x \\r', 'a  b', '   ', '\\u00a0x', '\\fx'].map(function (t) { return JSON.stringify(new Headers({ a: t }).get('a')); }).join()",
        "\"x\",\"x\",\"x\",\"a  b\",\"\",\"\u{a0}x\",\"\\fx\"",
    ),
    (
        "[100n, 1200n, 0n, -50n, 10n ** 30n].map(function (x) { return new Intl.NumberFormat('en-US', { maximumSignificantDigits: 3 }).format(x); }).join('|')",
        "100|1,200|0|-50|1,000,000,000,000,000,000,000,000,000,000",
    ),
    (
        "['count(//div)', ' count ( //div ) ', '1 + 2 * 3', '.5 + 1.', '1 div 2', '- 5'].map(function (t) { return document.evaluate(t, document.body, null, 1, null).numberValue; }).join(' ')",
        "1 1 7 1.5 0.5 -5",
    ),
    (
        "['x y', '//div[', '1 2'].map(function (t) { try { document.evaluate(t, document.body, null, 0, null); return 'read'; } catch (e) { return e.name; } }).join('|')",
        "SyntaxError|SyntaxError|SyntaxError",
    ),
];

const REFRESH: &str = "<!doctype html><head><meta http-equiv=refresh content='9999;url=aSPACESb'></head><body></body>";

/// What is read, and the `N` of the first of its two runs.
const READ: [(&str, &str, &str, usize); 22] = [
    ("a list of transforms", PAGE, "g.setAttribute('transform', 'matrix('.repeat(N / 7)); r.getCTM(); g.transform.baseVal.numberOfItems", 7_000),
    ("a length", PAGE, "r.setAttribute('x', '1'.repeat(N) + '!'); r.getBBox()", 4_000),
    ("a colour", PAGE, "at([{ color: 'rgb(' + sp(N) + 'x' }, { color: 'rgb(1, 2, 3)' }])", 4_000),
    ("a colour in three parts", PAGE, "at([{ color: 'rgb(' + sp(N) + '1,' + sp(N) + '1,' + sp(N) + '!' }, { color: 'rgb(1, 2, 3)' }])", 60),
    ("colours", PAGE, "at([{ boxShadow: 'rgb(1,2,3) 1px 1px 1px,'.repeat(N) }, { boxShadow: 'rgb(4,5,6) 1px 1px 1px,'.repeat(N) }])", 300),
    ("colours with a part missing", PAGE, "at([{ color: 'rgba('.repeat(N) + '1' }, { color: 'rgba('.repeat(N) + '2' }])", 800),
    ("a transform's name", PAGE, "at([{ transform: 'none' }, { transform: 'a'.repeat(N) }])", 4_000),
    ("a transform's argument", PAGE, "at([{ transform: 'none' }, { transform: 'translateX(' + '1'.repeat(N) + '!)' }])", 4_000),
    ("a matrix", PAGE, "new DOMMatrix('a'.repeat(N))", 4_000),
    ("a declaration", PAGE, "y.sheet.insertRule('b{color:x' + sp(N) + 'y}', 0); y.sheet.cssRules[0].style.length", 4_000),
    ("a style attribute", PAGE, "d.setAttribute('style', 'color:x' + sp(N) + 'y !important'); d.style.color", 4_000),
    ("a selector", PAGE, "y.sheet.cssRules[0].selectorText = 'b' + '/* '.repeat(N / 3)", 3_000),
    ("a selector with comments", PAGE, "y.sheet.cssRules[0].selectorText = '.b/**/'.repeat(N / 6)", 3_000),
    ("a condition", PAGE, "CSS.supports('(display:block)' + sp(N) + 'x')", 4_000),
    ("a size", PAGE, "CSS.supports('inline-size', '1'.repeat(N) + 'z')", 4_000),
    ("a margin", PAGE, "new IntersectionObserver(function () {}, { rootMargin: '1'.repeat(N) + 'z' })", 4_000),
    ("an element's name", PAGE, "customElements.define('a' + '-'.repeat(N) + '!', class extends HTMLElement {})", 4_000),
    ("a header", PAGE, "new Headers({ a: 'x' + sp(N) + 'y' })", 4_000),
    ("a request's header", PAGE, "var q = new XMLHttpRequest(); q.open('GET', '/a'); q.setRequestHeader('a', 'x' + sp(N) + 'y')", 4_000),
    ("an expression", PAGE, "document.createExpression('a|'.repeat(N) + 'a', null)", 1_000),
    ("a number", PAGE, "new Intl.NumberFormat('en-US').format(BigInt('1' + '0'.repeat(N) + '1'))", 1_000),
    ("a refresh", REFRESH, "", 4_000),
];

#[test]
fn texts_are_read_as_in_chrome_and_with_counted_work() {
    // SAFETY: the only test in this binary; nothing else reads the environment concurrently.
    unsafe { std::env::set_var("RUSTKIT_WORK_COUNTERS", "1") };
    let mut differ = Vec::new();
    for (js, want) in ANSWERS {
        let got = text(&page(PAGE), js);
        if got != want {
            differ.push(format!("{}\n    got    {got}\n    Chrome {want}", js.chars().take(90).collect::<String>()));
        }
    }
    let at = "function at(frames) { var a = d.animate(frames, 1000); a.pause(); a.currentTime = 400; }";
    for (name, html, js, n) in READ {
        let js = format!("{at} {js}");
        // The first page of a kind also pays for what later ones share.
        work(html, &js, n);
        let ((steps, bytes), (more_steps, more_bytes)) = (work(html, &js, n), work(html, &js, 8 * n));
        println!("{name}: {n} -> {steps} steps, {bytes} bytes; {} -> {more_steps} steps, {more_bytes} bytes", 8 * n);
        // The matcher counts whole blocks of 4,096 steps, so matches shorter than one are missing from the first run.
        if more_steps > steps * 16 + 1_000_000 || more_bytes > bytes * 16 {
            differ.push(format!("{name}: {steps} then {more_steps} steps, {bytes} then {more_bytes} bytes"));
        }
    }
    assert!(differ.is_empty(), "{} differ:\n{}", differ.len(), differ.join("\n"));
}
