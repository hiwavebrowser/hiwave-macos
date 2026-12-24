//! A box taken out of the flow inside an inline element: its lines are its own, not the inline's,
//! against Chrome 148 (`tools/parity_oracle/inline_lines_log.mjs`).

use super::*;

const CASES: &str = include_str!("../../../../tools/parity_oracle/inline_lines_cases.json");
const AHEM: &[u8] = include_bytes!("../../../rustkit-text/tests/fixtures/Ahem.ttf");

/// Pages that differ for another reason. One that starts to match fails the test.
/// The inline-block: its lines still count as the inline's, so what follows starts at its last
/// line's end instead of its right edge.
const GAPS: &[&str] = &["an inline-block with lines of its own"];

const ASK: &str = "(function () { var p = document.getElementById('p').getBoundingClientRect(), \
    t = document.getElementById('t').getBoundingClientRect(); \
    return [p.height, t.x - p.x, t.y - p.y].map(function (v) { return Math.round(v * 10) / 10; }).join(' '); })()";

#[test]
fn lines_of_a_box_out_of_the_flow_are_not_the_inlines_lines() {
    use base64::Engine as _;
    let cases: serde_json::Value = serde_json::from_str(CASES).unwrap();
    let face = base64::engine::general_purpose::STANDARD.encode(AHEM);
    let css = cases["css"].as_str().unwrap();
    // Off macOS there is no font and a letter is half its size wide: 20px makes it 10px, as in Ahem.
    // The baseline differs then, so what follows is compared by the line it is on.
    let css = if cfg!(target_os = "macos") { css.to_string() } else { css.replace("10px/20px", "20px/20px") };
    let mut wrong = Vec::new();
    for case in cases["cases"].as_array().unwrap() {
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("view");
        let html = format!(
            "<!doctype html><style>@font-face{{font-family:Ahem;src:url(data:font/ttf;base64,{face})}}{css}</style><body>{}",
            case["body"].as_str().unwrap()
        );
        engine.load_html(view, &html).expect("load_html");
        let got = engine.execute_script(view, ASK).expect("measure");
        let got = got.trim_start_matches("String(").trim_end_matches(')').trim_matches('"').to_string();
        let near = |text: &str, key: &str| {
            text.parse::<f64>().is_ok_and(|v| (v - case[key].as_f64().unwrap()).abs() < 0.6)
        };
        let parts: Vec<&str> = got.split(' ').collect();
        let line = |y: f64| (y / 20.0).floor();
        let same_line = |text: &str| text.parse::<f64>().is_ok_and(|y| line(y) == line(case["y"].as_f64().unwrap()));
        let same = parts.len() == 3 && near(parts[0], "height") && near(parts[1], "x") && same_line(parts[2]);
        if same == GAPS.contains(&case["name"].as_str().unwrap()) {
            wrong.push(format!("{}: Chrome {} {} {}, here {got}", case["name"], case["height"], case["x"], case["y"]));
        }
    }
    assert!(wrong.is_empty(), "{} differ, or match and are in GAPS (height, x and y of what follows):\n{}", wrong.len(), wrong.join("\n"));
}
