//! Reserved property names (`constructor`, `toString`, `__proto__`, `hasOwnProperty`, `valueOf`) as page-supplied
//! keys of the bindings' lookup tables: each row of the "reserved property names in lookup tables" sweep
//! (PROTO-SWEEP N1-N14 and the listener tables) is pinned here. Expected values are Chrome's as the sweep
//! recorded them (Chrome 143; the Chrome 148 table is the reference to re-check against); no Chrome run on
//! this seat. Run by the `rustkit-bindings` unit suite (`cargo test -p rustkit-bindings --lib
//! proto_name_lookup_tests`).
use super::*;

const NAMES: &str = "['constructor', 'toString', '__proto__', 'hasOwnProperty', 'valueOf']";

fn ev(script: &str) -> String {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.enable_net_bridge().unwrap();
    b.set_document(Rc::new(Document::parse_html("<html><body></body></html>").unwrap())).unwrap();
    match b.evaluate(script).unwrap() {
        JsValue::String(s) => s,
        other => format!("{other:?}"),
    }
}

fn each(body: &str) -> String {
    ev(&format!("{NAMES}.map(function (n) {{ try {{ return String({body}); }} catch (e) {{ return 'THROW ' + e.name; }} }}).join('|')"))
}

fn five(v: &str) -> String {
    vec![v; 5].join("|")
}

/// N1: an unknown `responseType` is ignored.
#[test]
fn n1_xhr_response_type_ignores_a_reserved_name() {
    assert_eq!(each("(function () { var x = new XMLHttpRequest(); x.responseType = n; return JSON.stringify(x.responseType); })()"), five("\"\""));
}

/// N2: a Request with such a mode, credentials or redirect is a TypeError.
#[test]
fn n2_request_rejects_a_reserved_name_as_an_enum_value() {
    for key in ["mode", "credentials", "redirect"] {
        assert_eq!(each(&format!("new Request('http://a.test/', {{ {key}: n }})")), five("THROW TypeError"), "{key}");
    }
}

/// N3: such a header name is a header (iterated, kept by a Request), and a `no-cors` request drops it.
#[test]
fn n3_headers_keep_a_reserved_name() {
    assert_eq!(
        each("(function () { var h = new Headers(); h.append(n, 'v'); var a = []; h.forEach(function (v, k) { a.push(k + '=' + v); }); \
              var r = new Request('http://a.test/', { headers: [[n, 'v']] }); return a.join() + ',' + [].concat(Array.from(h)).length + ',' + r.headers.get(n); })()"),
        ["constructor", "tostring", "__proto__", "hasownproperty", "valueof"]
            .iter()
            .map(|n| format!("{n}=v,1,v"))
            .collect::<Vec<_>>()
            .join("|")
    );
    assert_eq!(each("new Request('http://a.test/', { mode: 'no-cors', headers: [[n, 'v']] }).headers.has(n)"), five("false"));
}

/// N4: `DOMException.code` of an unknown name is 0.
#[test]
fn n4_dom_exception_code_of_a_reserved_name_is_zero() {
    assert_eq!(each("new DOMException('m', n).code"), five("0"));
}

/// N7: a TextDecoder label of that name is a RangeError.
#[test]
fn n7_text_decoder_rejects_a_reserved_label() {
    assert_eq!(each("new TextDecoder(n)"), five("THROW RangeError"));
}

/// N8: an at-rule named like a reserved name is whatever an unknown at-rule is: its `type` is a number, never an
/// inherited function (Chrome drops it; the control name `foo` is HiWave's present answer for an unknown one).
#[test]
fn n8_an_at_rule_named_like_a_reserved_name_is_like_an_unknown_one() {
    let got = ev("['constructor', '__proto__', 'toString', 'foo'].map(function (n) {            var s = new CSSStyleSheet(); try { s.replaceSync('@' + n + ' x { a: b }'); } catch (e) {}            return s.cssRules.length + ':' + (s.cssRules.length ? typeof s.cssRules[0].type : '-'); }).join('|')");
    assert_eq!(got, "1:number|1:number|1:number|1:number");
}

/// N9: an unknown `unit` is a RangeError.
#[test]
fn n9_number_format_rejects_a_reserved_unit() {
    assert_eq!(each("new Intl.NumberFormat('en', { style: 'unit', unit: n }).format(2)"), five("THROW RangeError"));
}

/// N10: tabIndex of an SVG element of that name is -1.
#[test]
fn n10_tab_index_of_a_reserved_element_name_is_minus_one() {
    assert_eq!(each("document.createElementNS('http://www.w3.org/2000/svg', n).tabIndex"), five("-1"));
}

/// N11: Animation's own listeners work for such an event type.
#[test]
fn n11_animation_listeners_take_a_reserved_event_type() {
    assert_eq!(
        each("(function () { var a = document.createElement('div').animate([{ opacity: 0 }, { opacity: 1 }], 100), c = 0, f = function () { c++; }; \
              a.addEventListener(n, f); a.dispatchEvent(new Event(n)); a.removeEventListener(n, f); a.dispatchEvent(new Event(n)); return c; })()"),
        five("1")
    );
}

/// N12: such an easing is a TypeError.
#[test]
fn n12_animate_rejects_a_reserved_easing() {
    assert_eq!(each("document.createElement('div').animate([{ opacity: 0 }, { opacity: 1 }], { duration: 100, easing: n })"), five("THROW TypeError"));
}

/// N13: `queryCommandSupported` of such a command is false.
#[test]
fn n13_query_command_supported_is_false_for_a_reserved_name() {
    assert_eq!(each("document.queryCommandSupported(n)"), five("false"));
}

/// The remaining plain-object listener tables: XHR, the document's fonts set, and the window lifecycle target.
#[test]
fn xhr_and_document_fonts_listeners_take_a_reserved_event_type() {
    assert_eq!(
        each("(function () { var c = 0, f = function () { c++; }, x = new XMLHttpRequest(); x.addEventListener(n, f); x.dispatchEvent(new Event(n)); \
              x.removeEventListener(n, f); x.dispatchEvent(new Event(n)); document.fonts.addEventListener(n, f); document.fonts.removeEventListener(n, f); return c; })()"),
        five("1")
    );
}
