//! What a script reads in the task in which it moves the focus: Chrome's answers.

use super::*;
use crate::restyle_plan::{built_elements_for_test, set_retained_styles_for_test};

fn answers(mode: RetainedStyles) -> Vec<String> {
    let recorded: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/focus_in_task_cases.json")).expect("json");
    set_retained_styles_for_test(Some(mode));
    let mut wrong = Vec::new();
    for case in recorded["cases"].as_array().expect("cases") {
        let text = |name: &str| case[name].as_str().expect("text").to_string();
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
        engine.load_html(view, recorded["page"].as_str().expect("page")).expect("load");
        let got = engine.execute_script(view, &format!("(function () {{ {} }})()", text("script"))).expect("script");
        let got = got.trim_start_matches("String(\"").trim_end_matches("\")").replace("\\\"", "\"");
        if got != text("answer") {
            wrong.push(format!("{}:\n   Chrome {}\n   here   {got}", text("name"), text("answer")));
        }
    }
    set_retained_styles_for_test(None);
    wrong
}

#[test]
fn a_read_sees_where_the_focus_went() {
    for mode in [RetainedStyles::Off, RetainedStyles::Boxes] {
        let wrong = answers(mode);
        assert!(wrong.is_empty(), "{mode:?}, {} differ:\n{}", wrong.len(), wrong.join("\n"));
    }
}

/// A move of the focus builds what a rule can restyle from it, in the read and after the task, however large the page.
#[test]
fn a_move_of_the_focus_builds_few_elements() {
    set_retained_styles_for_test(Some(RetainedStyles::Boxes));
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    let rows: String = (0..400).map(|i| format!("<p>a<b>b{i}</b></p>")).collect();
    let page = format!("<!doctype html><style>input:focus{{width:77px}}</style><div><input id=a><input id=b><button id=c>c</button></div>{rows}");
    engine.load_html(view, &page).expect("load");
    engine.execute_script(view, "a.style.color = 'red'; a.offsetWidth").expect("script");
    let mut run = |script: &str| {
        let before = built_elements_for_test();
        let got = engine.execute_script(view, script).expect("script");
        (got, built_elements_for_test() - before)
    };
    let (width, built) = run("a.focus(); a.offsetWidth === b.offsetWidth");
    assert_eq!(width, "Boolean(false)");
    assert!(built < 20, "{built} elements built");
    let (width, built) = run("b.focus(); a.offsetWidth < b.offsetWidth");
    assert_eq!(width, "Boolean(false)");
    assert!(built < 20, "{built} elements built");
    // No rule of the page reads it on a button: a box that is read does not wait for its outline.
    let (_, built) = run("c.focus(); c.offsetWidth");
    assert!(built < 20, "{built} elements built");
    set_retained_styles_for_test(None);
}
