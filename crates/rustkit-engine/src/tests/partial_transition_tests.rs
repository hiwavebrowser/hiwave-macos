//! Transitions and animations start, go on and end where a read comes between a write and its frame as Chrome 148 has
//! them: `getAnimations()`, the events, and the values read in the task that wrote. The cases and Chrome's answers are
//! in tools/parity_oracle/partial_transition_cases.json. A step is a script, or `frame`: the events up to then.

use super::animation_test_support::{load, pump};
use super::*;
use crate::restyle_plan::splices_for_test;

/// What differs from Chrome, with kept box trees as `mode` says.
fn differences(mode: Option<RetainedStyles>) -> Vec<String> {
    let text = include_str!("../../../../tools/parity_oracle/partial_transition_cases.json");
    let recorded: serde_json::Value = serde_json::from_str(text).expect("json");
    let text = |v: &serde_json::Value| v.as_str().expect("text").to_string();
    let mut wrong = Vec::new();
    for case in recorded["cases"].as_array().expect("cases") {
        set_retained_styles_for_test(mode);
        let (mut engine, view, _server) = load(&text(&case["html"]));
        let mut run = |engine: &mut Engine, script: &str| engine.execute_script(view, script).map_or_else(|e| format!("{e}"), |v| {
            v.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&v).to_string()
        });
        run(&mut engine, &text(&recorded["prelude"]));
        run(&mut engine, "document.body.getBoundingClientRect()");
        pump(&mut engine, view, 32, 16);
        let steps = case["steps"].as_array().expect("steps").iter().zip(case["chrome"].as_array().expect("answers"));
        for (n, (step, chrome)) in steps.enumerate() {
            let got = if step == "frame" {
                pump(&mut engine, view, 48, 16);
                run(&mut engine, "'events ' + ev.splice(0).join(' ')")
            } else {
                run(&mut engine, &format!("String((0, eval)({step}))"))
            };
            if got != text(chrome) {
                wrong.push(format!("{}, step {n}: {got}\n        Chrome: {}", text(&case["name"]), text(chrome)));
            }
        }
        set_retained_styles_for_test(None);
    }
    wrong
}

#[test]
fn transitions_beside_reads_are_chromes() {
    let wrong = differences(Some(RetainedStyles::Off));
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn transitions_beside_kept_boxes_are_chromes() {
    let before = splices_for_test().0;
    let wrong = differences(Some(RetainedStyles::Boxes));
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
    let splices = splices_for_test().0 - before;
    assert!(splices > 40, "{splices} splices");
}
