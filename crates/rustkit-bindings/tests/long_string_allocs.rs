//! Web APIs given a long string or a big file allocate in line with its length. `out += c` in a loop copies all of
//! `out` each time in this engine, so a value eight times as long cost 64 times as much: Wikipedia froze on one (#2195).
//! Bytes allocated are counted, not time, so the answer is the same on any machine.

use rustkit_bindings::DomBindings;
use rustkit_dom::Document;
use rustkit_js::{JsRuntime, JsValue};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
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

/// The bytes allocated while `js` sets `done` to true, with `N` a length and `x` a string of it.
fn allocated(js: &str, n: usize) -> u64 {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(Document::parse_html("<html><body><div id=t></div></body></html>").unwrap())).unwrap();
    let kept = RefCell::new(String::new());
    b.set_web_storage(Box::new(move |_, op, _, value| match op {
        "set" => {
            *kept.borrow_mut() = value.unwrap_or_default();
            JsValue::Boolean(true)
        }
        _ => JsValue::String(kept.borrow().clone()),
    }))
    .unwrap();
    let before = BYTES.with(Cell::get);
    b.evaluate(&format!("var done; (function () {{ var N = {n}, x = 'x'.repeat(N); {js} }})()")).unwrap();
    b.run_timers(100, 100).unwrap();
    let spent = BYTES.with(Cell::get) - before;
    let done = b.evaluate("String(done)").unwrap();
    assert!(matches!(&done, JsValue::String(s) if s == "true"), "{done:?}");
    spent
}

fn grows_with_the_length(js: &str) {
    let (short, long) = (allocated(js, 20_000), allocated(js, 160_000));
    assert!(long < short * 16, "8 times the length allocated {} times the bytes ({short}, {long})", long / short);
}

#[test]
fn utf_16_text() {
    grows_with_the_length(
        "var b = new Uint8Array(2 * N); for (var i = 0; i < b.length; i += 2) b[i] = 120; done = new TextDecoder('utf-16le').decode(b) === x;",
    );
}

#[test]
fn a_file_as_a_binary_string() {
    grows_with_the_length("var r = new FileReader(); r.onload = function () { done = r.result === x; }; r.readAsBinaryString(new Blob([x]));");
}

#[test]
fn a_file_as_a_data_url() {
    grows_with_the_length(
        "var r = new FileReader(); r.onload = function () { done = r.result === 'data:text/plain;base64,' + btoa(x); }; r.readAsDataURL(new Blob([x], { type: 'text/plain' }));",
    );
}

/// Every byte value comes back as itself: 0x80 to 0x9F are where windows-1252 and Latin-1 part.
#[test]
fn a_file_of_every_byte() {
    allocated(
        "var b = new Uint8Array(256), want = ''; for (var i = 0; i < 256; i++) { b[i] = i; want += String.fromCharCode(i); } \
         var file = new Blob([b]), r = new FileReader(), u = new FileReader(), text = false; \
         r.onload = function () { text = r.result === want; u.readAsDataURL(file); }; \
         u.onload = function () { done = text && u.result === 'data:application/octet-stream;base64,' + btoa(want); }; r.readAsBinaryString(file);",
        1,
    );
}

#[test]
fn the_rules_of_a_sheet() {
    grows_with_the_length(
        "var e = document.createElement('style'); e.textContent = '/* a */ p { color: red } ' + 'q { width: 1px } '.repeat(N / 40) + ' /* z */ b { content: \"/* kept */\" }'; \
         document.body.appendChild(e); var r = e.sheet.cssRules; \
         done = r.length === N / 40 + 2 && r[r.length - 1].style.content === '\"/* kept */\"';",
    );
}

#[test]
fn a_stored_value() {
    // An emoji; and what has to be written another way: a lone surrogate and U+10FFFF.
    for odd in ["\\uD83D\\uDE00", "\\uD800", "\\uDBFF\\uDFFF"] {
        grows_with_the_length(&format!("var v = x + '{odd}' + x; localStorage.setItem('a', v); done = localStorage.getItem('a') === v;"));
    }
}
