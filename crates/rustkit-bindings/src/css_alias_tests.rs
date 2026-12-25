//! The alias table in dom/js/06_inline_style.js is the one the cascade uses
//! (`rustkit_cssparser::property_alias`), and the JavaScript copy of the inline style answers as the
//! native one.

use super::*;

fn ev(b: &DomBindings, script: &str) -> String {
    match b.runtime.borrow_mut().evaluate_host_bookkeeping(script).unwrap() {
        JsValue::String(s) => s,
        other => format!("{other:?}"),
    }
}

#[test]
fn the_javascript_aliases_are_the_cascades() {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    let mut names: Vec<String> = rustkit_css::WEBKIT_ALIASES.iter().map(|n| format!("-webkit-{n}")).collect();
    names.extend(rustkit_css::RENAMED_ALIASES.iter().map(|(a, _)| a.to_string()));
    let aliases = names.len();
    names.extend(["color", "-webkit-box-flex", "-webkit-line-clamp", "constructor", "__proto__"].map(String::from));
    for name in &names {
        let got = ev(&b, &format!("return __rk.cssCanonicalName('{name}')"));
        assert_eq!(got, rustkit_css::canonical_property(name), "{name}");
    }
    assert_eq!(ev(&b, "return '' + __rk.cssAliasCount"), aliases.to_string());
    for (name, value) in [
        ("-webkit-border-radius", "10px 20px"),
        ("-webkit-border-radius", "10px   20px"),
        ("-webkit-border-radius", "10px 20px 5px"),
        ("-webkit-border-radius", "10px 20px / 5px"),
        ("-webkit-border-radius", "calc(1px + 2px)"),
        ("-webkit-border-radius", "calc(1px + 2px) 4px"),
        ("-webkit-border-radius", "var(--a) 2px"),
        ("-webkit-background-size", "10px"),
        ("-webkit-background-size", "calc(1px + 2px)"),
        ("-webkit-background-size", "cover"),
        ("-webkit-background-size", "10px, 50%"),
        ("-webkit-background-size", "10px 20px"),
        ("-webkit-perspective", "500"),
        ("-webkit-perspective", "5px"),
        ("-webkit-transform", "scale(2)"),
        ("border-radius", "10px 20px"),
    ] {
        let got = ev(&b, &format!("return __rk.cssAliasValue('{name}', '{value}')"));
        assert_eq!(got, rustkit_css::alias_value(name, value), "{name}: {value}");
    }
}
