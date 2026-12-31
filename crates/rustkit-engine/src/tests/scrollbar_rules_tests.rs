//! The `::-webkit-scrollbar` rules are looked for once per set of sheets, and an element still gets
//! what Chrome 148 gives it (tools/parity_oracle/scrollbar_rules_cases.json, css_cases_log.mjs).

use super::*;

const CASES: &str = include_str!("../../../../tools/parity_oracle/scrollbar_rules_cases.json");

#[test]
fn a_scrollbar_is_styled_as_in_chrome() {
    css_cases::check(CASES, "");
}

#[test]
fn the_rules_of_a_page_are_read_once_for_its_scrollbars() {
    const RULES: usize = 2000;
    const BOXES: usize = 40;
    let rules: String = (0..RULES).map(|n| format!(".r{n}{{color:red}}")).collect();
    let boxes = "<div class=s><p></p></div>".repeat(BOXES);
    let html = format!(
        "<!doctype html><style>.s{{height:20px;overflow:auto}}p{{height:50px}}.s::-webkit-scrollbar{{width:7px}}{rules}</style>\
         <b id=b></b>{boxes}"
    );
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    let read = || SCROLLBAR_RULES_READ.with(|c| c.replace(0));
    read();
    engine.load_html(view, &html).expect("load");
    let load = read();
    for n in 0..5 {
        let edit = format!("document.getElementById('b').appendChild(document.createElement('i')).textContent = '{n}'; document.body.offsetHeight");
        engine.execute_script(view, &edit).expect("script");
        engine.relayout(view).expect("relayout");
    }
    let edits = read();
    // One look at every rule for a set of sheets, however many boxes scroll and builds follow.
    assert!(load <= 2 * (RULES + 10), "the load read {load} rules");
    assert_eq!(edits, 0, "five edits read {edits} rules, {BOXES} boxes scroll");
}
