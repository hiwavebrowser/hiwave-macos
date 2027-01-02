//! `overflow` has no effect on an inline box (css-overflow-3 §3): what is in it is painted and hit whole, and it does not
//! scroll. `tools/parity_oracle/overflow_inline_cases.json` has the pages and Chrome 148's answers (`css_cases_log.mjs`).

use super::*;
use rustkit_layout::{Dimensions, DisplayCommand, DisplayList, Rect};

#[test]
fn an_inline_is_hit_whole_and_does_not_scroll() {
    css_cases::check(include_str!("../../../../tools/parity_oracle/overflow_inline_cases.json"), "");
}

#[test]
fn an_inline_clips_nothing_it_paints() {
    let engine = Engine::new(EngineConfig::default()).expect("engine");
    let clips = |style: &str| {
        let html = format!(
            "<div><span style='overflow:hidden;{style}'><i style='display:inline-block;width:50px;height:50px;background:red'></i></span></div>"
        );
        let document = Document::parse_html(&html).expect("parse");
        let mut root = engine.build_layout_from_document(&document, &[]);
        root.layout(&Dimensions { content: Rect::new(0.0, 0.0, 800.0, 0.0), ..Default::default() });
        DisplayList::build(&root).commands.iter().filter(|c| matches!(c, DisplayCommand::PushClip(_))).count()
    };
    assert_eq!(clips(""), 0, "an inline");
    assert_eq!(clips("position:relative"), 0, "a relative inline");
    assert_eq!(clips("display:inline-block;height:20px"), 1, "an inline-block");
}
