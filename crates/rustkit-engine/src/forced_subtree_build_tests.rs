//! FORCED-SUBTREE-BUILD: a geometry read after an insert styles and builds the written subtrees
//! and their ancestors, not the page (microsoft trigger map #2925: 121 forced builds walked
//! about 460 elements each where the writes reached a median of 22). The layout pass stays whole;
//! what a forced build charges the script budget (`forced_layout_elements`) is what it walked.
//! Chrome 148 values: docs/diagnostics/2026-12-07/forced-subtree-build/.
//!
//! The splice is `RUSTKIT_RETAINED_STYLES=boxes`'s (option (a), #2927): the tests run in that mode.

use super::*;

const SCRIPT: &str = include_str!("../../../docs/diagnostics/2026-12-07/forced-subtree-build/script.js");

/// What the two forced builds (the two inserts) are charged: each styles the box, the inserted
/// `p`, its sibling (`.a + p`) and the ancestors (about 7), and lays out the whole tree, charged at
/// 1/8 of an element per box (about 26): about 66 in all, where two full builds charge 413.
const MOST_WALKED: u64 = 80;

fn read(engine: &mut Engine, view: EngineViewId, expr: &str) -> String {
    let value = engine.execute_script(view, &format!("String({expr})")).unwrap();
    value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value).to_string()
}

fn run(page: &str, root: &str) -> (String, u64, u64) {
    set_retained_styles_for_test(Some(RetainedStyles::Boxes));
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 200 }).expect("view");
    engine.load_html(view, page).expect("load_html");
    let forced = engine.relayout_stats(view).unwrap().forced_layouts;
    let walked = forced_layout_elements();
    engine.execute_script(view, &format!("var ROOT = {root};\n{SCRIPT}")).unwrap();
    let walked = forced_layout_elements().wrapping_sub(walked);
    let forced = engine.relayout_stats(view).unwrap().forced_layouts - forced;
    set_retained_styles_for_test(None);
    (read(&mut engine, view, "window.__w"), forced, walked)
}

#[test]
fn reads_after_light_dom_inserts_build_the_written_subtrees() {
    let page = include_str!("../../../docs/diagnostics/2026-12-07/forced-subtree-build/page-light.html");
    let (values, forced, walked) = run(page, "document");
    assert_eq!(values, "80,90,110,2100", "Chrome 148");
    assert_eq!(forced, 2, "each insert's first read lays out");
    assert!(walked <= MOST_WALKED, "the two forced builds walked {walked} elements");
}

#[test]
fn reads_after_shadow_tree_inserts_build_the_written_subtrees() {
    let page = include_str!("../../../docs/diagnostics/2026-12-07/forced-subtree-build/page-shadow.html");
    let (values, forced, walked) = run(page, "document.getElementById('host').shadowRoot");
    assert_eq!(values, "80,90,110,2100", "Chrome 148");
    assert_eq!(forced, 2, "each insert's first read lays out");
    assert!(walked <= MOST_WALKED, "the two forced builds walked {walked} elements");
}

/// The gate's arm: under `boxes-verify` each forced splice is compared with a full build beside it,
/// and the two forced builds of each case did splice.
#[test]
fn forced_splices_match_a_full_build_under_boxes_verify() {
    for (name, page, root) in [
        ("light", include_str!("../../../docs/diagnostics/2026-12-07/forced-subtree-build/page-light.html"), "document"),
        ("shadow", include_str!("../../../docs/diagnostics/2026-12-07/forced-subtree-build/page-shadow.html"), "document.getElementById('host').shadowRoot"),
    ] {
        set_retained_styles_for_test(Some(RetainedStyles::BoxesVerify));
        let (mismatches, spliced) = (splice_mismatches_for_test(), splices_for_test().0);
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 200 }).expect("view");
        engine.load_html(view, page).expect("load_html");
        engine.execute_script(view, &format!("var ROOT = {root};\n{SCRIPT}")).unwrap();
        let values = read(&mut engine, view, "window.__w");
        set_retained_styles_for_test(None);
        assert_eq!(values, "80,90,110,2100", "{name}: Chrome 148");
        assert_eq!(splice_mismatches_for_test() - mismatches, 0, "{name}: a forced splice differs from a full build");
        assert!(splices_for_test().0 - spliced >= 2, "{name}: the forced builds did not splice (last miss {:?})", splices_for_test().1);
    }
}
