//! Intl with the engine's own ICU4X Intl behind `web_intl.js`: which constructor is whose, and the locale data the engine's
//! ones bring. Every expected string is what Chrome 148.0.7778.216 printed for the same call (headless, en-US / de-DE / ja-JP).
//!
//! The shim keeps NumberFormat, DateTimeFormat, Locale and RelativeTimeFormat (the engine's do worse than the Chrome pins in
//! `web_intl_tests`: currency and percent, `formatToParts`, date components, week/text info). The engine's Collator, ListFormat,
//! PluralRules and Segmenter are the page's, so they follow the locale asked for instead of resolving everything to en-US.

use super::*;

fn bindings() -> DomBindings {
    DomBindings::new(JsRuntime::new().unwrap()).unwrap()
}

fn ev(bindings: &DomBindings, script: &str) -> String {
    match bindings.evaluate(script).unwrap() {
        JsValue::String(s) => s,
        JsValue::Number(n) => n.to_string(),
        other => panic!("{script} evaluated to {other:?}"),
    }
}

/// Every Intl function the page had before the engine's Intl came in (the shim's own list). A page that used one still finds it.
#[test]
fn every_intl_function_a_page_had_before_is_still_there() {
    let b = bindings();
    let names = ev(
        &b,
        "['Collator','DateTimeFormat','ListFormat','Locale','NumberFormat','PluralRules','RelativeTimeFormat','Segmenter','getCanonicalLocales']\
         .filter(function (k) { return typeof Intl[k] !== 'function'; }).join(',')",
    );
    assert_eq!(names, "", "missing from Intl");
    // The shim-owned four are the shim's, with the behaviour the Chrome pins in `web_intl_tests` need.
    assert_eq!(ev(&b, "new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' }).format(5)"), "$5.00");
    assert_eq!(ev(&b, "new Intl.RelativeTimeFormat('en').format(-1, 'day')"), "1 day ago");
    assert_eq!(ev(&b, "typeof new Intl.Locale('en-US').getWeekInfo"), "function");
    assert_eq!(ev(&b, "typeof new Intl.NumberFormat('en-US').formatToParts"), "function");
}

#[test]
fn list_format_follows_the_locale() {
    let b = bindings();
    for (locale, and, or) in [
        ("en-US", "a, b, and c", "a, b, or c"),
        ("de-DE", "a, b und c", "a, b oder c"),
        ("ja-JP", "a、b、c", "a、b、またはc"),
    ] {
        assert_eq!(ev(&b, &format!("new Intl.ListFormat('{locale}').format(['a','b','c'])")), and, "{locale} conjunction");
        assert_eq!(
            ev(&b, &format!("new Intl.ListFormat('{locale}', {{ type: 'disjunction' }}).format(['a','b','c'])")),
            or,
            "{locale} disjunction"
        );
    }
}

#[test]
fn plural_rules_follow_the_locale() {
    let b = bindings();
    let cardinal = |l: &str| ev(&b, &format!("var p = new Intl.PluralRules('{l}'); [0,1,2,5,21].map(function (n) {{ return p.select(n); }}).join(',')"));
    let ordinal = |l: &str| {
        ev(&b, &format!("var p = new Intl.PluralRules('{l}', {{ type: 'ordinal' }}); [1,2,3,4,11,21].map(function (n) {{ return p.select(n); }}).join(',')"))
    };
    assert_eq!(cardinal("en-US"), "other,one,other,other,other");
    assert_eq!(cardinal("de-DE"), "other,one,other,other,other");
    assert_eq!(cardinal("ja-JP"), "other,other,other,other,other");
    assert_eq!(ordinal("en-US"), "one,two,few,other,other,one");
    assert_eq!(ordinal("de-DE"), "other,other,other,other,other,other");
    assert_eq!(ordinal("ja-JP"), "other,other,other,other,other,other");
}

#[test]
fn collator_follows_the_locale() {
    let b = bindings();
    let sort = |l: &str, items: &str| ev(&b, &format!("{items}.sort(new Intl.Collator('{l}').compare).join('')"));
    for l in ["en-US", "de-DE", "ja-JP"] {
        assert_eq!(sort(l, "['z','a','ä','Z','A','é','e']"), "aAäeézZ", "{l}");
    }
    // Swedish sorts ä and ö after z; the en-US shim sorted them with a and o.
    assert_eq!(sort("sv", "['z','a','ä','o','ö']"), "aozäö");
    assert_eq!(ev(&b, "['a10','a2','a1'].sort(new Intl.Collator('de', { numeric: true }).compare).join(',')"), "a1,a2,a10");
}

#[test]
fn segmenter_follows_the_locale_data() {
    let b = bindings();
    for l in ["en-US", "de-DE", "ja-JP"] {
        assert_eq!(
            ev(&b, &format!("Array.from(new Intl.Segmenter('{l}', {{ granularity: 'word' }}).segment('今日は天気です。Hello world')).map(function (s) {{ return s.segment; }}).join('|')")),
            "今日|は|天気|です|。|Hello| |world",
            "{l} words"
        );
        assert_eq!(
            ev(&b, &format!("Array.from(new Intl.Segmenter('{l}').segment('e\\u0301🇩🇪👍🏽')).length")),
            "3",
            "{l} graphemes"
        );
    }
}

/// R2 on #1986: a child realm installs the shim lazily, and the engine's Intl is there from the start, so the four shim-owned
/// constructors read before the install were the engine's and failed `instanceof` after it. Reading one installs first.
#[test]
fn a_frames_shim_owned_constructors_are_one_object_before_and_after_the_install() {
    let t = crate::child_realm_tests::tree();
    let probe = "var A = Intl.NumberFormat, D = Intl.DateTimeFormat, L = Intl.Locale, R = Intl.RelativeTimeFormat; \
                 (1234.5).toLocaleString(); \
                 [A === Intl.NumberFormat, new A() instanceof Intl.NumberFormat, D === Intl.DateTimeFormat, L === Intl.Locale, \
                  R === Intl.RelativeTimeFormat, new A('en-US', { style: 'currency', currency: 'USD' }).format(5)].join()";
    assert_eq!(crate::child_realm_tests::ev(&t.child, probe), "true,true,true,true,true,$5.00");
    // And with the install triggered by toLocaleString first, the other order.
    let fresh = t.parent.new_child().unwrap();
    assert_eq!(
        crate::child_realm_tests::ev(&fresh, "(1).toLocaleString(); [new Intl.NumberFormat('en-US', { style: 'percent' }).format(0.5), Intl.NumberFormat === Intl.NumberFormat].join()"),
        "50%,true"
    );
}

/// R2 on #1986: a worker's Intl is the page's (the engine's four constructors it formats worse are the shim's there too).
#[test]
fn a_worker_formats_as_the_page_does() {
    use crate::web_worker_tests::{bound, ev, pump_until, serve};
    let b = bound();
    b.evaluate("var seen = null, w = new Worker('http://a.test/l.js'); w.onmessage = function (e) { seen = e.data; };").unwrap();
    serve(&b, "postMessage(new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' }).format(5) + '|' + new Intl.NumberFormat('en-US', { style: 'percent' }).format(0.5) + '|' + typeof Intl.ListFormat);");
    assert!(pump_until(&b, "seen !== null"), "no answer");
    assert_eq!(ev(&b, "String(seen)"), "$5.00|50%|function");
}
