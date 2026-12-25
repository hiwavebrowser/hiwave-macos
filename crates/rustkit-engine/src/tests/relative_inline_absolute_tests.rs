//! A `position: relative` inline with only an absolute box in it is that box's containing block,
//! and the line and the margins around it are as if it were not there.
//!
//! `tools/parity_oracle/relative_inline_absolute_cases.json` (`grid_flexible_row_log.mjs --file
//! relative_inline_absolute_cases.json --write`, Chrome 148).
#![cfg(feature = "headless")]

use super::*;
use rustkit_layout::layout_memo::{set_memo_min_subtree, set_memo_mode, MemoMode};

/// Not as in Chrome: the space in a dropped or empty inline is lost, and on a line with only a
/// `<br>` the inline's rect stands at the top of the line, not half a leading below it.
const GAPS: &[&str] = &["space-inside", "height-with-a-break"];

fn check(which: impl Fn(&str) -> bool) {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/relative_inline_absolute_cases.json")).unwrap();
    let (w, h) = (data["viewport"][0].as_u64().unwrap() as u32, data["viewport"][1].as_u64().unwrap() as u32);
    let (mut wrong, mut ran) = (Vec::new(), 0);
    for case in data["cases"].as_array().unwrap() {
        let of = |key: &str| case[key].as_str().unwrap();
        if !which(of("name")) {
            continue;
        }
        ran += 1;
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, w, h)).expect("view");
        for mode in [MemoMode::On, MemoMode::Verify] {
            set_memo_mode(Some(mode));
            set_memo_min_subtree(Some(1));
            engine.load_html(view, of("html")).expect("load_html");
            let got = engine.execute_script(view, data["expr"].as_str().unwrap()).expect("script");
            let got = got.trim_start_matches("String(\"").trim_end_matches("\")");
            if (got == of("chrome_boxes")) == GAPS.contains(&of("name")) {
                wrong.push(format!("{} ({mode:?})\n  rustkit {got}\n  chrome  {}", of("name"), of("chrome_boxes")));
            }
        }
        set_memo_mode(None);
        set_memo_min_subtree(None);
    }
    assert!(ran > 5, "{ran} cases");
    assert!(wrong.is_empty(), "{} wrong (or on GAPS and right)\n{}", wrong.len(), wrong.join("\n"));
}

/// The pages about spaces: 4px each, nearly all of it `word-spacing`, so that no font matters.
fn has_a_space(name: &str) -> bool {
    name.contains("space")
}

#[test]
fn a_relative_inline_is_the_containing_block_of_its_only_box() {
    check(|name| !has_a_space(name));
}

#[test]
fn a_relative_inline_with_only_an_absolute_box_adds_no_space() {
    check(has_a_space);
}
