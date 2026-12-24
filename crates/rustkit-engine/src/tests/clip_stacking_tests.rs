//! The paint order inside a box that clips but is no stacking context, against Chrome 148
//! (`tools/parity_oracle/clip_stacking_log.mjs`): the element at a point and the colour painted there.

use super::*;

const CASES: &str = include_str!("../../../../tools/parity_oracle/clip_stacking_cases.json");

/// Cases that differ and why. One that starts to match fails the test.
const GAPS: &[(&str, &str)] = &[
    ("nested clips", "a box is not lifted past a clipping box inside another"),
    ("out of the clip box", "a box is not lifted past the clipping box to the context above"),
    ("an absolute box past a static clip, against one outside", "a box is not lifted past the clipping box to the context above"),
    ("drop-down, relative row, over later content", "a box is not lifted past the clipping box to the context above"),
    ("negative against the clip box's own background", "a negative z-index stays in the clipping box, over its background"),
];

/// A box that a clipping box above it does not contain, against what comes after the clipping box
/// (`tools/parity_oracle/clip_lift_log.mjs`).
const LIFT_CASES: &str = include_str!("../../../../tools/parity_oracle/clip_lift_cases.json");

#[test]
fn a_clipping_box_orders_what_it_holds_as_chrome_does() {
    same_as_chrome(CASES, GAPS);
}

#[test]
fn a_box_past_a_clipping_box_is_ordered_with_what_follows_as_chrome_does() {
    same_as_chrome(LIFT_CASES, &[]);
}

fn same_as_chrome(cases: &str, gaps: &[(&str, &str)]) {
    let cases: serde_json::Value = serde_json::from_str(cases).unwrap();
    let mut wrong = Vec::new();
    for case in cases["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, 400, 300)).expect("view");
        engine.load_html(view, case["html"].as_str().unwrap()).expect("load_html");
        if let Some(top) = case["scroll"].as_u64() {
            engine.execute_script(view, &format!("document.getElementById('box').scrollTop = {top}; 0")).expect("scroll");
        }
        engine.render_view(view).expect("render");
        let path = std::env::temp_dir().join(format!("rustkit-clip-stacking-{}-{:p}.ppm", std::process::id(), &wrong));
        engine.capture_frame(view, path.to_str().unwrap()).expect("capture");
        let ppm = std::fs::read(&path).expect("frame");
        let _ = std::fs::remove_file(&path);
        let at = ppm.len() - 400 * 300 * 3 + (50 * 400 + 50) * 3;
        let red = ppm[at] > 200 && ppm[at + 1] < 50 && ppm[at + 2] < 50;
        let hit = engine
            .execute_script(view, "(function () { var e = document.elementFromPoint(50, 50); return e.id || e.localName; })()")
            .expect("elementFromPoint");
        let hit = hit.trim_start_matches("String(").trim_end_matches(')').trim_matches('"').to_string();
        let same = (hit.as_str(), red) == (case["hit"].as_str().unwrap(), case["red"].as_bool().unwrap());
        match (same, gaps.iter().any(|(gap, _)| *gap == name)) {
            (false, false) => wrong.push(format!("{name}: Chrome {} red {}, here {hit} red {red}", case["hit"], case["red"])),
            (true, true) => wrong.push(format!("{name}: matches now, take it out of GAPS")),
            _ => {}
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}
