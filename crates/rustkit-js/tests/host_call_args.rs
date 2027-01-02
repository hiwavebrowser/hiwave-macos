//! The passage into a registered host function: what each value arrives as, and what a call allocates on the way.
//! Allocations are counted, not timed; each thread counts its own.

use rustkit_js::{JsRuntime, JsValue};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct Counting;
thread_local! {
    static ALLOCS: Cell<u64> = const { Cell::new(0) };
}
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let _ = ALLOCS.try_with(|n| n.set(n.get() + 1));
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static A: Counting = Counting;

#[test]
fn a_call_allocates_the_texts_it_hands_over_and_no_more() {
    let mut rt = JsRuntime::new().unwrap();
    rt.register_host_function("take", 2, Box::new(|args| JsValue::Number(args.len() as f64))).unwrap();
    rt.register_host_function("give", 0, Box::new(|_| JsValue::String("a short text".into()))).unwrap();
    let mut per_call = |call: &str| {
        let script = format!("(function(){{ for (var i = 0; i < 1000; i++) {call}; }})()");
        rt.evaluate_script(&script).unwrap(); // warm up
        let before = ALLOCS.with(Cell::get);
        for _ in 0..10 {
            rt.evaluate_script(&script).unwrap();
        }
        (ALLOCS.with(Cell::get) - before) as f64 / 10_000.0
    };
    // The loop and its compilation.
    let idle = per_call("i");
    for (call, texts) in [
        ("take()", 0.0),
        ("take(i)", 0.0),
        ("take(i, null, true, undefined, 1.5, take, [], {})", 0.0),
        ("take('a text', i)", 1.0),
        ("take('\\u00e9t\\u00e9', 'two')", 2.0),
        ("give()", 1.0),
    ] {
        let made = per_call(call) - idle;
        println!("{call}: {made:.3} allocations");
        assert!((texts - 0.1..texts + 0.3).contains(&made), "{call}: {made:.3} allocations a call, {texts} wanted");
    }
}

#[test]
fn every_kind_of_value_arrives_as_before() {
    let mut rt = JsRuntime::new().unwrap();
    rt.register_html_dda_function("dda").unwrap();
    let calls: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = calls.clone();
    rt.register_host_function(
        "take",
        2,
        Box::new(move |args| {
            seen.borrow_mut().push(args.iter().map(|a| format!("{a:?}")).collect::<Vec<_>>().join(" "));
            args.first().cloned().unwrap_or(JsValue::Undefined)
        }),
    )
    .unwrap();
    let long = "ab".repeat(100);
    let wide = "\u{e9}\u{1f600}".repeat(60);
    let script = format!(
        "take(); take(undefined, null, true, false, 42, -0, 3.5, NaN);\
         take('', 'caf\\u00e9', '\\ud83d\\ude00', 'x\\ud800y', '{long}');\
         take({{}}, [], function(){{}}, class {{}}, Symbol('s'), 10n, dda(), new Proxy([], {{}}));\
         take(0, 1, 2, 3, 4, 5, 6, 7, 8, 'ten');\
         [take('{long}') === '{long}', take('{wide}') === '{wide}', take('x\\ud800') === 'x\\ufffd',\
          Reflect.ownKeys(take).join(), take.length, take.name].join(' ')"
    );
    let said = rt.evaluate_script(&script).unwrap();
    assert_eq!(format!("{said:?}"), r#"String("true true true length,name 2 take")"#);
    let calls = calls.borrow();
    assert_eq!(calls[0], "");
    assert_eq!(
        calls[1],
        "Undefined Null Boolean(true) Boolean(false) Number(42.0) Number(-0.0) Number(3.5) Number(NaN)"
    );
    assert_eq!(calls[2], format!("String(\"\") String(\"café\") String(\"😀\") String(\"x\u{fffd}y\") String(\"{long}\")"));
    assert_eq!(calls[3], "Object Array Function Function Object Object Undefined Object");
    assert_eq!(
        calls[4],
        "Number(0.0) Number(1.0) Number(2.0) Number(3.0) Number(4.0) Number(5.0) Number(6.0) Number(7.0) Number(8.0) String(\"ten\")"
    );
}
