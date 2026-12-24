//! Where an inline element's lines end up near floats, against Chrome 148 (`tools/parity_oracle/inline_wrap_log.mjs`).

use super::*;

const CASES: &str = include_str!("../../../../tools/parity_oracle/inline_wrap_cases.json");
const AHEM: &[u8] = include_bytes!("../../../rustkit-text/tests/fixtures/Ahem.ttf");

const ASK: &str = "(function () { var p = document.getElementById('p').getBoundingClientRect(), \
    t = document.getElementById('t').getBoundingClientRect(); \
    return [p.height, t.x - p.x, t.y - p.y].map(function (v) { return Math.round(v * 10) / 10; }).join(' '); })()";

/// Not as in Chrome yet. Off this list once it is right.
const GAPS: &[&str] = &["a picture in the paragraph, in the span"];

fn same_as_chrome(group: &str) {
    use base64::Engine as _;
    let cases: serde_json::Value = serde_json::from_str(CASES).unwrap();
    let face = base64::engine::general_purpose::STANDARD.encode(AHEM);
    // Only macOS measures with Ahem. Elsewhere a letter is half the font size wide: at 20px it is
    // Ahem's 10 again, and only the baseline differs, so `y` counts by line there.
    let mac = cfg!(target_os = "macos");
    let size = if mac { "10px/20px Ahem" } else { "20px/20px Ahem" };
    let css = cases["css"].as_str().unwrap().replace("10px/20px Ahem", size);
    let mut wrong = Vec::new();
    for case in cases[group].as_array().unwrap() {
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
            let chrome = case[key].as_f64().unwrap();
            text.parse::<f64>().is_ok_and(|v| match key {
                "y" if !mac => (v / 20.0).floor() == (chrome / 20.0).floor(),
                _ => (v - chrome).abs() < 0.6,
            })
        };
        let parts: Vec<&str> = got.split(' ').collect();
        let right = parts.len() == 3 && near(parts[0], "height") && near(parts[1], "x") && near(parts[2], "y");
        if right == GAPS.contains(&case["name"].as_str().unwrap()) {
            wrong.push(format!("{}: Chrome {} {} {}, here {got}", case["name"], case["height"], case["x"], case["y"]));
        }
    }
    assert!(wrong.is_empty(), "{} not as expected (height, x and y of what follows; `GAPS` differ):\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn an_inline_wraps_past_floats_as_in_chrome() {
    same_as_chrome("floats");
}

#[test]
fn clicks_on_wrapped_links_land_as_in_chrome() {
    use base64::Engine as _;
    let cases: serde_json::Value = serde_json::from_str(include_str!("zz_clicks.json")).unwrap();
    let face = base64::engine::general_purpose::STANDARD.encode(AHEM);
    let size = if cfg!(target_os = "macos") { "10px/20px Ahem" } else { "20px/20px Ahem" };
    let css = cases["css"].as_str().unwrap().replace("10px/20px Ahem", size);
    let mut out = String::new();
    let mut wrong = 0;
    for case in cases["cases"].as_array().unwrap() {
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("view");
        let html = format!(
            "<!doctype html><style>@font-face{{font-family:Ahem;src:url(data:font/ttf;base64,{face})}}{css}</style><body>{}",
            case["body"].as_str().unwrap()
        );
        engine.load_html(view, &html).expect("load_html");
        let got = engine.execute_script(view, cases["ask"].as_str().unwrap()).expect("ask");
        let got = got.trim_start_matches("String(").trim_end_matches(')').trim_matches('"').to_string();
        let chrome = case["chrome"].as_str().unwrap();
        wrong += (got != chrome) as u32;
        out += &format!("CLICK {}\nCLICK   chrome {chrome}\nCLICK   here   {got}\n", case["name"]);
    }
    assert!(wrong == 0, "{wrong} wrong\n{out}");
}
