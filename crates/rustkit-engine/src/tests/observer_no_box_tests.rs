//! IntersectionObserver on targets with no box, or a box of no size: a target that is not rendered is
//! out, and each hide and show is an entry. Expected entries are Chrome's
//! (`tools/parity_oracle/observer_no_box_cases.json`, `css_cases_log.mjs`). And ResizeObserver, which
//! reads such a target as 0 by 0 (`resize_no_box_cases.json`).

use super::*;

const CASES: &str = include_str!("../../../../tools/parity_oracle/observer_no_box_cases.json");

const RESIZE_CASES: &str = include_str!("../../../../tools/parity_oracle/resize_no_box_cases.json");

fn check(name: &str) {
    check_in(CASES, name);
}

/// Compares the case's log; says whether the last build styled hidden parts for a read of them.
fn check_in(cases: &str, name: &str) -> bool {
    let file: serde_json::Value = serde_json::from_str(cases).unwrap();
    assert_eq!(file["chrome"], "148.0.7778.216");
    let case = file["cases"].as_array().unwrap().iter().find(|c| c["name"] == name).expect("case");
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    engine.load_html(view, case["html"].as_str().unwrap()).expect("load");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    for _ in 0..70 {
        rt.block_on(engine.pump_live(view, 16));
    }
    let got = engine.execute_script(view, "said()").expect("said");
    let got = got.strip_prefix("String(\"").and_then(|g| g.strip_suffix("\")")).unwrap_or(&got);
    let split = |s: &str| s.split(" | ").map(str::to_string).collect::<Vec<_>>();
    assert_eq!(split(got), split(case["chrome"].as_str().unwrap()), "{name}");
    engine.views[&view].lay.hidden_styles.walked.get()
}

#[test]
fn a_target_with_no_box_is_out() {
    check("no_box");
    check("never_in_the_document");
    check("a_shadow_host");
}

#[test]
fn each_hide_and_show_of_a_target_is_an_entry() {
    check("shown_and_hidden_again");
    check("taken_out_and_put_back");
}

#[test]
fn a_box_of_no_size_is_in_where_it_touches_the_root() {
    check("a_box_of_no_size");
    check("an_inline_of_no_text");
}

#[test]
fn a_root_thresholds_and_margins_do_not_bring_in_a_hidden_target() {
    check("a_root_of_its_own");
    check("a_root_that_is_hidden");
    check("thresholds_and_margins");
}

/// And its style is not read: a read would have every build style the hidden parts of the page.
#[test]
fn a_resize_target_with_no_box_is_0_by_0() {
    assert!(!check_in(RESIZE_CASES, "no_box"));
    check_in(RESIZE_CASES, "observed_again");
}

#[test]
fn each_hide_and_show_of_a_resize_target_is_an_entry() {
    assert!(!check_in(RESIZE_CASES, "hidden_and_shown"));
    check_in(RESIZE_CASES, "out_of_the_document");
    check_in(RESIZE_CASES, "to_zero_and_back");
}

#[test]
fn a_resize_target_of_no_size_gets_its_first_entry() {
    check_in(RESIZE_CASES, "no_size");
    check_in(RESIZE_CASES, "inline_text");
    check_in(RESIZE_CASES, "svg");
}
