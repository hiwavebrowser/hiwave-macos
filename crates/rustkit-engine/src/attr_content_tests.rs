//! ATTR-CONTENT: `content: attr(name)` generates the originating element's
//! attribute value as text. It generated nothing, static or written by
//! script. Chrome 148 values: docs/diagnostics/2026-12-07/attr-content/chrome-148.txt.

use super::*;

const PAGE: &str = r#"<!doctype html><html><head><style>
body{margin:0;font:16px/20px monospace}
div{height:20px}
#a::after{content:attr(data-label)}
#b::before{content:"(" attr(title) ")"}
#c::before{content:"(" attr(data-missing) ")"}
#d::after{content:attr(data-x, "fb")}
#e::after{content:attr(DATA-LABEL)}
#f::after{content:attr(data-label)}
#g::after{content:attr(data-q)}
#h::after{content:attr(data-label) " / alt"}
</style></head><body>
<div id="a" data-label="Hello"></div>
<div id="b" title="T i">x</div>
<div id="c"></div>
<div id="d"></div>
<div id="e" data-label="Up"></div>
<div id="f" data-label="old"></div>
<div id="g" data-q='say "hi" \o/'></div>
<div id="h" data-label="L"></div>
</body></html>"#;

fn loaded() -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 200 }).expect("view");
    engine.load_html(view, PAGE).expect("load_html");
    (engine, view)
}

/// The text the box of `#id` shows, its pseudos' included.
fn shown(engine: &Engine, id: &str) -> String {
    fn by_id<'a>(b: &'a LayoutBox, id: &str) -> Option<&'a LayoutBox> {
        if b.identity.as_ref().is_some_and(|i| i.selector == format!("#{id}")) {
            return Some(b);
        }
        b.children.iter().find_map(|c| by_id(c, id))
    }
    fn texts(b: &LayoutBox, out: &mut String) {
        if let BoxType::Text(t) = &b.box_type {
            out.push_str(t);
        }
        for c in &b.children {
            texts(c, out);
        }
    }
    let view = engine.views.keys().next().copied().expect("view");
    let root = engine.views[&view].layout.as_ref().expect("layout");
    let mut out = String::new();
    texts(by_id(root, id).unwrap_or_else(|| panic!("no box #{id}")), &mut out);
    out
}

#[test]
fn attr_in_content_generates_the_attribute_value() {
    let (engine, _) = loaded();
    let got: Vec<(&str, String)> = ["a", "b", "c", "d", "e", "g", "h"].iter().map(|id| (*id, shown(&engine, id))).collect();
    let chrome = vec![
        ("a", "Hello".to_string()),
        ("b", "(T i)x".to_string()),
        ("c", "()".to_string()),
        ("d", "fb".to_string()),
        ("e", "Up".to_string()),
        ("g", r#"say "hi" \o/"#.to_string()),
        ("h", "L / alt".to_string()),
    ];
    assert_eq!(got, chrome);
}

#[test]
fn a_script_write_to_the_attribute_changes_the_text() {
    let (mut engine, view) = loaded();
    assert_eq!(shown(&engine, "f"), "old");
    engine
        .execute_script(view, "document.getElementById('f').setAttribute('data-label', 'new!')")
        .expect("script");
    assert_eq!(shown(&engine, "f"), "new!", "Chrome: the pseudo follows the attribute");
}
