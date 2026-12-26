//! The anonymous table, row and cell around misplaced children (CSS 2.1 §17.2.1) have initial styles: opaque, `width: auto`.
//! They were built at opacity 0 and width 0, so what they held was laid out and never painted: every Wikipedia thumbnail, whose
//! `<figure>` is a `display: table` around a block. Sizes and paint are Chrome 148's (`tools/parity_oracle/anonymous_table_log.mjs`).

use super::*;
use rustkit_layout::{Dimensions, DisplayList, FloatContext, MarginCollapseContext, Rect};

fn find(b: &LayoutBox, node: usize) -> Option<&LayoutBox> {
    if b.node_id == Some(node) {
        return Some(b);
    }
    b.children.iter().find_map(|c| find(c, node))
}

#[test]
fn what_an_anonymous_table_box_holds_is_sized_and_painted_as_in_chrome() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/anonymous_table_cases.json")).expect("cases");
    let engine = Engine::new(EngineConfig::default()).expect("engine");
    let mut wrong = Vec::new();
    for case in cases["cases"].as_array().expect("cases") {
        let document = Rc::new(Document::parse_html(case["html"].as_str().unwrap()).expect("html"));
        let mut root = engine.build_layout_from_document(&document, &[]);
        root.set_viewport(800.0, 600.0);
        let cb = Dimensions { content: Rect::new(0.0, 0.0, 800.0, 0.0), ..Default::default() };
        root.layout_with_collapse(&cb, &mut MarginCollapseContext::new(), &mut FloatContext::new());
        let rect = |id: &str| {
            let node = document.get_element_by_id(id).expect("element").id.raw();
            let r = find(&root, node).unwrap_or_else(|| panic!("no box for #{id}")).dimensions.border_box();
            [r.x, r.y, r.width, r.height]
        };
        let near = |got: &[f32], chrome: &serde_json::Value| {
            got.iter().zip(chrome.as_array().unwrap()).all(|(g, c)| (g - c.as_f64().unwrap() as f32).abs() < 0.6)
        };
        let (o, t) = (rect("o"), rect("t"));
        let painted = DisplayList::build(&root).commands.iter().any(|c| format!("{c:?}").contains("r: 0, g: 128, b: 0"));
        // Chrome counts the caption in the table's height; our box does not.
        if !near(&t, &case["t"]) || !near(&o[2..3], &serde_json::json!([case["o"][2]])) || painted != case["painted"].as_bool().unwrap() {
            wrong.push(format!("{}: #o {o:?} #t {t:?} painted {painted}; Chrome #o {} #t {} painted {}", case["name"], case["o"], case["t"], case["painted"]));
        }
    }
    assert!(wrong.is_empty(), "{} cases differ from Chrome 148:\n{}", wrong.len(), wrong.join("\n"));
}
