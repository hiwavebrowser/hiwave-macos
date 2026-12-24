//! What a long `localStorage` value costs. en.wikipedia.org keeps its script modules there, 890,000 characters with 32
//! outside the basic plane, and one such character made every write copy the value once per character: 10 s of a load.

use super::*;
use std::collections::HashMap;

/// A document over a store in memory; page script can count its calls to `charAt` and `charCodeAt`.
fn bound() -> DomBindings {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(Document::parse_html("<html><body></body></html>").unwrap())).unwrap();
    let items = RefCell::new(HashMap::<String, String>::new());
    b.set_web_storage(Box::new(move |area, op, key, value| {
        let key = format!("{area} {}", key.unwrap_or_default());
        match op {
            "get" => items.borrow().get(&key).map_or(JsValue::Null, |v| JsValue::String(v.clone())),
            "set" => {
                items.borrow_mut().insert(key, value.unwrap_or_default());
                JsValue::Boolean(true)
            }
            _ => JsValue::Null,
        }
    }))
    .unwrap();
    b
}

fn ev(b: &DomBindings, script: &str) -> String {
    match b.evaluate(script).unwrap() {
        JsValue::String(s) => s,
        other => format!("{other:?}"),
    }
}

/// Steps are counted (`rustkit_js::work_units`: a call or a loop's turn), so the budget holds on any machine.
#[test]
fn a_long_value_with_an_emoji_is_not_walked_by_character() {
    let b = bound();
    b.evaluate("var v = 'x'.repeat(20000) + '\\uD83D\\uDE00' + 'y'.repeat(20000)").unwrap();
    let before = rustkit_js::work_units();
    assert_eq!(ev(&b, "localStorage.setItem('a', v); String(localStorage.getItem('a') === v)"), "true");
    let steps = rustkit_js::work_units().wrapping_sub(before);
    assert!(steps < 200, "{steps} steps to write and read 40,000 characters");
}

/// A page's setter on `Array.prototype` sees none of a stored value and cannot change it.
#[test]
fn a_setter_on_the_array_prototype_does_not_reach_a_stored_value() {
    let b = bound();
    assert_eq!(
        ev(
            &b,
            "var hits = 0; for (var i = 0; i < 6; i++) Object.defineProperty(Array.prototype, i, { set: function () { hits++; }, configurable: true }); \
             var v = 'a\\uD800b\\uDBFF\\uDFFFc'; localStorage.setItem('a', v); var same = localStorage.getItem('a') === v; \
             for (i = 0; i < 6; i++) delete Array.prototype[i]; hits + '|' + same",
        ),
        "0|true"
    );
}

#[test]
fn every_string_comes_back_as_it_went_in() {
    let b = bound();
    assert_eq!(
        ev(
            &b,
            "var M = '\\uDBFF\\uDFFF', wrong = []; \
             ['', 'plain', '\\u00e9', '\\uD83D\\uDE00', '\\uD83D', '\\uDE00', 'a\\uD83Db', 'a\\uDE00\\uD83D', '\\uD83D\\uD83D\\uDE00', \
              M, M + M, 'a' + M + 'b', M + 'd800', '\\uD800' + M, M + '\\uDFFF', '\\uDBFF' + M, '\\uDBFF', '\\uDFFF\\uDBFF', \
              '\\uD800\\uD800\\uD800', 'x\\uDFFF' + M + 'y\\uD83D\\uDE00z'].forEach(function (s, i) { \
                 localStorage.setItem('k', s); if (localStorage.getItem('k') !== s) wrong.push('value ' + i); \
                 sessionStorage.setItem('k' + s, 'v' + i); if (sessionStorage.getItem('k' + s) !== 'v' + i) wrong.push('key ' + i); }); \
             wrong.join()",
        ),
        ""
    );
}
