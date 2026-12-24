//! A click beside a wrapped link does not land on the link: along every line of the paragraph, the
//! element under the point against Chrome 148 (`tools/parity_oracle/wrapped_link_click_log.mjs`).

use super::*;

const AHEM: &[u8] = include_bytes!("../../../rustkit-text/tests/fixtures/Ahem.ttf");

pub(super) fn page(css: &str, body: &str) -> (Engine, EngineViewId) {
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

fn cases() -> serde_json::Value {
    serde_json::from_str(include_str!("../../../../tools/parity_oracle/wrapped_link_click_cases.json")).unwrap()
}

/// What `script` answers on each page of `group`, with the page.
fn answers(data: &serde_json::Value, group: &str, script: &str) -> Vec<(serde_json::Value, String)> {
    let answer = |case: &serde_json::Value| {
        let (mut engine, view) = page(data["css"].as_str().unwrap(), case["body"].as_str().unwrap());
        let got = engine.execute_script(view, script).expect("ask");
        (case.clone(), got.trim_start_matches("String(").trim_end_matches(')').trim_matches('"').to_string())
    };
    data[group]["cases"].as_array().unwrap().iter().map(answer).collect()
}

/// Each page as in Chrome, but one with a reason (`why`), which is not so yet.
fn same_as_chrome(group: &str) {
    let data = cases();
    let all = answers(&data, group, data[group]["ask"].as_str().unwrap());
    let wrong: Vec<_> = (all.iter().filter(|(case, got)| (case["chrome"] != got.as_str()) == case["why"].is_null()))
        .map(|(case, got)| format!("{} ({})\n  chrome {}\n  here   {got}", case["name"], case["why"], case["chrome"].as_str().unwrap()))
        .collect();
    assert!(wrong.is_empty(), "{} of {} pages wrong\n{}", wrong.len(), all.len(), wrong.join("\n"));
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

/// Also on the pages whose lines we place elsewhere than Chrome.
#[test]
fn a_click_lands_where_the_letters_are() {
    let data = cases();
    let mut wrong = Vec::new();
    for group in ["lines", "elsewhere", "between"] {
        for (case, got) in answers(&data, group, data["match"].as_str().unwrap()) {
            // With letters twice Ahem's height (`page`) these lines overlap.
            let overlap = !cfg!(target_os = "macos") && case["name"] == "lines as high as the text";
            if case["match"] != got.as_str() && !overlap {
                wrong.push(format!("{}: chrome {}, here {got}", case["name"], case["match"]));
            }
        }
    }
    assert!(wrong.is_empty(), "{} pages wrong\n{}", wrong.len(), wrong.join("\n"));
}

/// Known gaps, each with its reason (`why`): one that is right by now belongs in the first list.
#[test]
fn the_pages_with_lines_elsewhere_are_still_known_gaps() {
    let data = cases();
    let right: Vec<_> = (answers(&data, "elsewhere", data["elsewhere"]["ask"].as_str().unwrap()).into_iter())
        .filter(|(case, got)| case["chrome"] == got.as_str())
        .map(|(case, _)| format!("{} ({})", case["name"], case["why"]))
        .collect();
    assert!(right.is_empty(), "as in Chrome now, move to PAGES: {}", right.join("; "));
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

/// Its place against Chrome's is in the `between` pages.
#[test]
fn a_low_picture_in_a_wrapped_link_is_hit_where_it_is_painted() {
    let css = "body{margin:0;font:10px/20px Ahem;width:200px}p{margin:0}b{display:inline-block;width:40px;height:10px;background:rgb(1,2,3)}";
    let (mut engine, view) = page(css, "<p id=p>xxxx xxx <a id=a>xxxxx xxxxxx xxx <b id=b></b> xxxxx</a> xx</p>");
    let list = engine.views[&view].display_list.as_ref().expect("display list");
    let painted: Vec<_> = (list.commands.iter())
        .filter_map(|c| match c {
            rustkit_layout::DisplayCommand::SolidColor(color, r) if (color.r, color.g, color.b) == (1, 2, 3) => Some((r.x, r.y, r.width, r.height)),
            _ => None,
        })
        .collect();
    let [(x, y, w, h)] = painted[..] else { panic!("painted {painted:?}") };
    assert_eq!((w, h), (40.0, 10.0));
    for (at_x, at_y, on) in [
        (x + 1.0, y + 1.0, true), (x + w - 1.0, y + h - 1.0, true), (x + w / 2.0, y + h / 2.0, true),
        (x - 1.0, y + 1.0, false), (x + w + 1.0, y + 1.0, false), (x + w / 2.0, y - 1.0, false), (x + w / 2.0, y + h + 1.0, false),
    ] {
        let got = engine.execute_script(view, &format!("document.elementFromPoint({at_x}, {at_y}).id === 'b'")).expect("ask");
        assert!(got.contains(if on { "true" } else { "false" }), "{at_x},{at_y}: on the picture {got}, painted {painted:?}");
    }
}
