//! `:defined` and `:empty` on an ancestor, an earlier sibling and in lists, as Chrome 148 has them: which elements a rule
//! styles and a query finds, at the start and after each step. tools/parity_oracle/defined_empty_cases.json has the
//! page, the steps, the selectors and Chrome's answers.

use super::animation_test_support::{load, pump};
use super::*;

/// What differs from Chrome. `frames`: a frame passes after each step, before anything is read.
fn differences(frames: bool) -> Vec<String> {
    let text = include_str!("../../../../tools/parity_oracle/defined_empty_cases.json");
    let recorded: serde_json::Value = serde_json::from_str(text).expect("json");
    let text = |v: &serde_json::Value| v.as_str().expect("text").to_string();
    let mut wrong = Vec::new();
    for case in recorded["cases"].as_array().expect("cases") {
        let selector = text(&case["selector"]);
        let html = format!("<!doctype html><style>{selector}{{z-index:7}}</style>{}", text(&recorded["body"]));
        let (mut engine, view, _server) = load(&html);
        let mut run = |engine: &mut Engine, script: &str| engine.execute_script(view, script).map_or_else(|e| format!("{e}"), |v| {
            v.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&v).to_string()
        });
        run(&mut engine, &text(&recorded["prelude"]));
        let steps = recorded["steps"].as_array().expect("steps").iter().map(&text);
        for (step, chrome) in steps.zip(case["chrome"].as_array().expect("answers").iter().map(&text)) {
            run(&mut engine, &step);
            if frames {
                pump(&mut engine, view, 32, 16);
            }
            for got in [run(&mut engine, "styled()"), run(&mut engine, &format!("matched({selector:?})"))] {
                if got != chrome {
                    wrong.push(format!("{selector}, {step}: [{got}], Chrome [{chrome}]"));
                }
            }
        }
    }
    wrong
}

#[test]
fn defined_and_empty_hold_where_chrome_says() {
    let wrong = differences(false);
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn defined_and_empty_hold_where_chrome_says_after_a_frame() {
    let wrong = differences(true);
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// The frame after a definition shows what waited for it, with no write and no read beside it.
#[test]
fn what_waits_for_a_definition_is_painted_after_it() {
    let (mut engine, view, _server) = load(
        "<!doctype html><style>x-c:not(:defined) p,x-c:not(:defined) + p{visibility:hidden}</style>\
         <x-c><p>inside</p></x-c><p>beside</p>",
    );
    let painted = |engine: &Engine| -> Vec<String> {
        let list = engine.views.get(&view).and_then(|v| v.display_list.as_ref()).expect("display list");
        list.commands.iter().filter_map(|c| match c {
            rustkit_layout::DisplayCommand::Text { text, .. } => Some(text.trim().to_string()),
            _ => None,
        }).collect()
    };
    pump(&mut engine, view, 32, 16);
    assert_eq!(painted(&engine), Vec::<String>::new());
    engine.execute_script(view, "customElements.define('x-c', class extends HTMLElement {})").expect("script");
    pump(&mut engine, view, 32, 16);
    assert_eq!(painted(&engine), ["inside", "beside"]);
}
