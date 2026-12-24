//! Pages compared with Chromium's answers. Each case in a
//! `tools/parity_oracle/*_cases.json` file is a page and a script read;
//! `declaration_list_log.mjs <file> --write` stores what the pinned Chromium
//! says, and no answer is typed by hand.

use super::*;

fn assert_cases_match_chromium(cases: &str) {
    let doc: serde_json::Value = serde_json::from_str(cases).expect("cases");
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let mut wrong = Vec::new();
    let cases = doc["cases"].as_array().expect("cases");
    for case in cases {
        let text = |key: &str| case[key].as_str().expect("text").to_string();
        assert!(!text("chrome").is_empty(), "no Chromium answer for {}", text("name"));
        let view = engine
            .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
            .expect("view");
        engine.load_html(view, &text("html")).expect("load");
        let ours = engine.execute_script(view, &text("expr")).expect("script");
        let chrome = format!("String({:?})", text("chrome"));
        if ours != chrome {
            wrong.push(format!("{}\n  chrome {chrome}\n  ours   {ours}", text("name")));
        }
        engine.destroy_view(view).expect("destroy");
    }
    assert!(wrong.is_empty(), "{} of {} wrong:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

/// `inherit`, `initial`, `unset`, `revert` and `all` (`css_wide`).
#[test]
fn css_wide_keywords_match_chromium() {
    assert_cases_match_chromium(include_str!("../../../../tools/parity_oracle/css_wide_cases.json"));
}

/// The same keywords with `!important`, and the flow they reset. The file is
/// written but not measured until its `oracle` names a Chromium: nothing is
/// compared before that, and every case is after.
#[test]
fn css_wide_important_keywords_match_chromium() {
    let cases = include_str!("../../../../tools/parity_oracle/css_wide_important_cases.json");
    let doc: serde_json::Value = serde_json::from_str(cases).expect("cases");
    if doc["oracle"] == "" {
        eprintln!("NOT MEASURED: css_wide_important_cases.json has no Chromium answers yet");
        return;
    }
    assert_cases_match_chromium(cases);
}

/// `<a>` without `href`, `background-clip` in the shorthand, the text fill.
#[test]
fn css_text_paint_matches_chromium() {
    assert_cases_match_chromium(include_str!("../../../../tools/parity_oracle/css_text_paint_cases.json"));
}

/// Wrapped text in a box out of the flow, deep inside an inline box, makes no
/// line there: `#header { display: inline }` around a fixed menu with a hidden
/// panel took three lines, and the page started that much lower.
#[test]
fn out_of_flow_text_in_an_inline_takes_no_line() {
    assert_cases_match_chromium(include_str!("../../../../tools/parity_oracle/inline_out_of_flow_text_cases.json"));
}
