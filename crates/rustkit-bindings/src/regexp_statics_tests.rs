//! REGEXP-STATICS-EMBEDDER: the bindings' injected scripts run regexes on paths a page triggers (a
//! style read, CSS.supports, getComputedStyle, a selector, URL parsing); each match overwrote the
//! page's `RegExp.$1`, so `if (/(\d+)/.test(x)) el.style.left = RegExp.$1 + 'px'` wrote `px`. The
//! engine now leaves the statics to the page's own code (`regexp-statics-embedder`,
//! third_party/boa_engine/patches). Its own test module so it does not collide with `lib.rs`'s.

use super::*;

const PAGE: &str = "<!DOCTYPE html><html><head><title>T</title><style>.a { color: red }</style></head>\
                    <body><div id=\"d\" class=\"a\" style=\"color: blue\">x</div></body></html>";

/// `js` as the page's own script (as a page's scripts run), its completion value as a string.
fn page(js: &str) -> String {
    let bindings = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    bindings.set_document(Rc::new(Document::parse_html(PAGE).unwrap())).unwrap();
    match bindings.evaluate_as_page_script(js) {
        Ok(JsValue::String(s)) => s,
        Ok(other) => format!("{other:?}"),
        Err(e) => format!("THREW {e}"),
    }
}

#[test]
fn the_bindings_leave_the_pages_regexp_match_alone() {
    let js = "var el = document.getElementById('d'), seen = []; \
              function after(what, f) { f(); seen.push(what + '=' + RegExp.$1); } \
              /(\\d+)/.test('x42'); \
              after('style read', function () { return el.style.left + el.style['0'] + el.style.nope; }); \
              after('style write', function () { el.style.setProperty('margin-top', '1px', 'important'); el.style.cssText = 'color: green; left: 2px'; }); \
              after('computed', function () { var c = getComputedStyle(el); return c.marginTop + c['0'] + c.getPropertyValue('color'); }); \
              after('supports', function () { return CSS.supports('display', 'flex') + CSS.supports('(display: grid) and (color: red)'); }); \
              after('selector', function () { return document.querySelectorAll('div.a, #d > span').length + el.matches('[class~=a]'); }); \
              after('url', function () { return new URL('http://h.test/a/../b?c=1#d').href + new URLSearchParams('a=1&b=2').get('b'); }); \
              after('rule', function () { var r = document.styleSheets[0].cssRules[0].style; r.color = 'blue'; return r.color + r['0']; }); \
              el.style.left = RegExp.$1 + 'px'; \
              seen.join(',') + '|' + el.style.left";
    assert_eq!(
        page(js),
        "style read=42,style write=42,computed=42,supports=42,selector=42,url=42,rule=42|42px"
    );
}

/// The page's own code still sets them, a listener the bindings dispatch to included.
#[test]
fn a_page_listener_the_bindings_call_still_sets_them() {
    let js = "var el = document.getElementById('d'); /(\\d+)/.test('x42'); \
              el.addEventListener('click', function () { /(c)(l)/.test('click'); }); el.click(); \
              [RegExp.$1, RegExp.$2, RegExp.lastMatch, RegExp.input].join('|')";
    assert_eq!(page(js), "c|l|cl|click");
}

/// #2168 R1: the page's other ways to run code are the page's too: a string timer, `new Function`,
/// direct and indirect `eval`.
#[test]
fn a_string_timer_function_and_eval_are_the_pages_code() {
    let bindings = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    bindings.set_document(Rc::new(Document::parse_html(PAGE).unwrap())).unwrap();
    let read = |b: &DomBindings, js: &str| match b.evaluate_as_page_script(js) {
        Ok(JsValue::String(s)) => s,
        other => format!("{other:?}"),
    };
    bindings.evaluate_as_page_script("setTimeout(\"/(s)(t)/.test('st')\", 0)").unwrap();
    bindings.run_timers(1000, 100).unwrap();
    assert_eq!(read(&bindings, "RegExp.$1 + RegExp.$2"), "st", "a string timer");
    assert_eq!(read(&bindings, "new Function(\"/(n)(f)/.test('nf')\")(); RegExp.$1 + RegExp.$2"), "nf");
    assert_eq!(read(&bindings, "eval(\"/(d)(e)/.test('de')\"); RegExp.$1 + RegExp.$2"), "de");
    assert_eq!(read(&bindings, "(0, eval)(\"/(i)(e)/.test('ie')\"); RegExp.$1 + RegExp.$2"), "ie");
}
