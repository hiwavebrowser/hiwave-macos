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

#[test]
fn a_long_value_with_an_emoji_is_not_walked_by_character() {
    let b = bound();
    let calls = ev(
        &b,
        "var n = 0; ['charAt', 'charCodeAt'].forEach(function (k) { \
             var f = String.prototype[k]; String.prototype[k] = function (i) { n++; return f.call(this, i); }; }); \
         var v = 'x'.repeat(20000) + '\\uD83D\\uDE00' + 'y'.repeat(20000); \
         localStorage.setItem('a', v); var same = localStorage.getItem('a') === v; n + '|' + same",
    );
    assert_eq!(calls, "0|true", "calls to charAt and charCodeAt | the value came back");
}

/// A value that does hold a lone surrogate is walked, once, and not copied per character: 600,000 characters took
/// minutes when it was.
#[test]
fn a_long_value_with_a_lone_surrogate_takes_linear_time() {
    let b = bound();
    let began = std::time::Instant::now();
    let same = ev(
        &b,
        "var v = '\\uD800' + 'x'.repeat(600000) + '\\uDBFF\\uDFFF'; localStorage.setItem('a', v); \
         String(localStorage.getItem('a') === v)",
    );
    assert_eq!(same, "true");
    assert!(began.elapsed().as_secs() < 20, "{:?}", began.elapsed());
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
