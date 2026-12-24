//! A click beside a wrapped link does not land on the link: along every line of the paragraph, the
//! element under the point against Chrome 148 (`tools/parity_oracle/wrapped_link_click_log.mjs`).

use super::*;

const AHEM: &[u8] = include_bytes!("../../../rustkit-text/tests/fixtures/Ahem.ttf");

fn page(css: &str, body: &str) -> (Engine, EngineViewId) {
    use base64::Engine as _;
    let face = base64::engine::general_purpose::STANDARD.encode(AHEM);
    // Elsewhere than on macOS a letter is half the font size wide, not Ahem's whole.
    let size = if cfg!(target_os = "macos") { "10px/20px Ahem" } else { "20px/20px Ahem" };
    let css = css.replace("10px/20px Ahem", size);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("view");
    let html = format!(
        "<!doctype html><style>@font-face{{font-family:Ahem;src:url(data:font/ttf;base64,{face})}}{css}</style><body>{body}"
    );
    engine.load_html(view, &html).expect("load_html");
    (engine, view)
}

fn same_as_chrome(group: &str) {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/wrapped_link_click_cases.json")).unwrap();
    let (css, ask) = (data["css"].as_str().unwrap(), data[group]["ask"].as_str().unwrap());
    let cases = data[group]["cases"].as_array().unwrap();
    let mut wrong = Vec::new();
    for case in cases {
        let (mut engine, view) = page(css, case["body"].as_str().unwrap());
        let got = engine.execute_script(view, ask).expect("ask");
        let got = got.trim_start_matches("String(").trim_end_matches(')').trim_matches('"').to_string();
        let chrome = case["chrome"].as_str().unwrap();
        if got != chrome {
            wrong.push(format!("{}\n  chrome {chrome}\n  here   {got}", case["name"]));
        }
    }
    assert!(wrong.is_empty(), "{} of {} pages wrong\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

#[test]
fn a_click_along_a_wrapped_link_lands_as_in_chrome() {
    same_as_chrome("lines");
}

#[test]
#[cfg(target_os = "macos")]
fn a_click_between_the_lines_of_a_wrapped_link_lands_as_in_chrome() {
    same_as_chrome("between");
}

/// The link to follow, the cursor and a double click's word go by the same lines.
#[test]
fn the_cursor_and_the_link_to_follow_go_by_the_lines_of_a_wrapped_link() {
    let css = "body{margin:0;font:10px/20px Ahem;width:200px}p{margin:0}a{cursor:pointer}";
    let (mut engine, view) = page(css, "<p>xxxx xxx <a href='https://a.test/'>xxxxx xxxxxx xxx xxxx xxxxx</a> xx xxx</p>");
    for (x, y, on) in [(15.0, 10.0, false), (115.0, 10.0, true), (75.0, 30.0, true), (175.0, 30.0, false), (25.0, 50.0, true), (85.0, 50.0, false)] {
        assert_eq!(engine.link_at_point(view, x, y).is_some(), on, "link at {x},{y}");
        engine.mouse_move_at_point(view, x, y);
        assert_eq!(engine.hover_feedback(view).unwrap().cursor == "pointer", on, "cursor at {x},{y}");
    }
}
