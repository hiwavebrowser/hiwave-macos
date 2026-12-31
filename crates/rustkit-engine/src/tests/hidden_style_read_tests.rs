//! A read of an element in a hidden part of the page styles that element and those above it, and
//! nothing else (`docs/layout/HIDDEN_STYLES.md`). Expected values are Chrome's
//! (`tools/parity_oracle/hidden_style_cases.json`, `css_cases_log.mjs`).

use super::*;

const CASES: &str = include_str!("../../../../tools/parity_oracle/hidden_style_cases.json");

fn load(html: &str) -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    engine.load_html(view, html).expect("load");
    (engine, view)
}

fn eval(engine: &mut Engine, view: EngineViewId, script: &str) -> String {
    let out = engine.execute_script(view, script).expect("script");
    out.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&out).to_string()
}

fn cases() -> Vec<serde_json::Value> {
    let file: serde_json::Value = serde_json::from_str(CASES).unwrap();
    assert_eq!(file["chrome"], "148.0.7778.216");
    file["cases"].as_array().unwrap().clone()
}

#[test]
fn hidden_elements_read_as_in_chrome() {
    let mut wrong = Vec::new();
    for case in cases() {
        let (mut engine, view) = load(case["html"].as_str().unwrap());
        let got = eval(&mut engine, view, case["js"].as_str().unwrap());
        let name = case["name"].as_str().unwrap();
        for (step, (got, chrome)) in got.split(" | ").zip(case["chrome"].as_str().unwrap().split(" | ")).enumerate() {
            for (got, chrome) in got.split(" / ").zip(chrome.split(" / ")) {
                if got != chrome {
                    wrong.push(format!("{name} step {step}: chrome {chrome:?}, engine {got:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} reads differ:\n{}", wrong.len(), wrong.join("\n"));
}

fn hidden_list(count: usize) -> String {
    let items: String = (0..count).map(|i| format!("<li class=c{i}><b>{i}</b></li>")).collect();
    format!(
        "<!doctype html><style>#h{{display:none}} b{{color:rgb(1,2,3)}}</style><body><p id=v>v</p>\
         <div id=h><ul>{items}</ul></div></body>"
    )
}

/// The element's style is there for a read in the task that wrote it: one build for the write, none for
/// the read.
#[test]
fn a_write_and_a_read_of_a_hidden_element_cost_one_style_build() {
    let (mut engine, view) = load(&hidden_list(100));
    let got = eval(
        &mut engine,
        view,
        "var b = document.querySelector('.c7 b'), out = []; \
         for (var i = 0; i < 5; i++) { document.getElementById('h').style.color = b.style.color = 'rgb(' + i + ', 0, 0)'; \
         out.push(getComputedStyle(b).color, getComputedStyle(b.parentNode).color); } out.join(' ')",
    );
    let expected: Vec<String> = (0..5).map(|i| format!("rgb({i}, 0, 0) rgb({i}, 0, 0)")).collect();
    assert_eq!(got, expected.join(" "));
    let stats = engine.relayout_stats(view).unwrap();
    assert!(stats.forced_layouts + stats.forced_styles <= 5, "{} layouts, {} styles", stats.forced_layouts, stats.forced_styles);
}

/// An svg that was hidden when script read it has its content styled once it is shown.
#[test]
fn an_svg_read_while_hidden_has_its_content_styled_when_shown() {
    let (mut engine, view) = load(
        "<!doctype html><style>.off{display:none} #r{font-size:19px}</style><body><p>v</p><div id=h class=off>\
         <svg id=g width=10 height=10><g id=k><rect id=r></rect></g></svg></div></body>",
    );
    let read = |engine: &mut Engine, id: &str| eval(engine, view, &format!("getComputedStyle(document.getElementById('{id}')).fontSize"));
    assert_eq!(read(&mut engine, "g"), "16px");
    eval(&mut engine, view, "document.getElementById('h').style.color = 'red'; document.getElementById('h').className = ''; 1");
    assert_eq!(read(&mut engine, "r"), "19px");
}
