//! WIKI-PAGE-TOOLS-DROPDOWN: an inline-flex box whose items have no
//! baseline sits on a baseline synthesized from its first item's border box
//! (css-flexbox-1 §8.5), not on its own bottom edge.
//!
//! Wikipedia's page-tools button (`.cdx-button--icon-only`, inline-flex,
//! `min-height: 32px`, a 1px transparent border, `overflow: hidden`) holds
//! an empty 20px icon block and an absolutely positioned label. Chrome 148
//! puts the line's baseline at the icon's bottom, so the descent fits
//! inside the button and the toolbar is 32 tall; we used the button's bottom
//! edge, hung the strut's descent under it, and the toolbar was 35.11, so
//! the tab labels sat 1.55 px low. Chrome 148 (CfT 148.0.7778.216) line
//! heights at 14px sans-serif.

use super::*;

fn heights(html: &str, ids: &[&str]) -> Vec<f64> {
    let mut engine =
        Engine::new_page(EngineConfig::default(), None, Arc::new(AtomicU64::new(0))).expect("engine");
    let view = engine.create_page_view(Bounds::new(0, 0, 600, 400)).expect("page view");
    engine.load_html(view, html).expect("load");
    ids.iter()
        .map(|id| {
            let v = engine
                .execute_script(view, &format!("document.getElementById('{id}').getBoundingClientRect().height"))
                .unwrap();
            v.trim_start_matches("Number(")
                .trim_end_matches(')')
                .parse()
                .unwrap_or_else(|_| panic!("{id}: {v}"))
        })
        .collect()
}

#[test]
fn an_inline_flex_without_item_baselines_sits_on_its_first_items_bottom() {
    let got = heights(
        "<body style=\"margin:0;font:14px sans-serif\">\
         <div id=w1><span style=\"display:inline-flex;align-items:center;min-height:32px;\
         border:1px solid transparent;overflow:hidden\"><span style=\"display:block;width:20px;height:20px\"></span></span></div>\
         <div id=w2><span style=\"display:inline-flex;flex-direction:column\">\
         <span style=\"display:block;width:20px;height:20px\"></span><span style=\"display:block;width:20px;height:7px\"></span></span></div>\
         <div style=\"display:flex\"><div id=w3><label style=\"display:inline-flex;align-items:center;justify-content:center;\
         min-width:32px;min-height:32px;padding:0;border:1px solid transparent;box-sizing:border-box;overflow:hidden\">\
         <span style=\"display:block;width:20px;height:20px\"></span>\n\n\
         <span style=\"display:block;position:absolute;width:1px;height:1px;overflow:hidden\">Tools</span></label></div></div>",
        &["w1", "w2", "w3"],
    );
    let chrome = [34.0, 27.0, 32.0];
    let wrong: Vec<String> = ["w1", "w2", "w3"]
        .iter()
        .zip(got.iter().zip(chrome))
        .filter(|(_, (g, c))| (*g - c).abs() > 0.5)
        .map(|(id, (g, c))| format!("{id}: {g:.2}, Chrome {c}"))
        .collect();
    assert!(wrong.is_empty(), "line heights off Chrome:\n{}", wrong.join("\n"));
}
