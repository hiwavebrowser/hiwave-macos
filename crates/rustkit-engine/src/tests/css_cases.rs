//! Runs the cases of a `css_cases_log.mjs` file: each is a page and an expression, with the string
//! Chrome 148 answers.

use super::*;

/// The cases of `file` whose name starts with `prefix`: every answer is Chrome's, a number within 0.5. A case with a `gap`
/// (the reason) is known to differ; once it does not, the check asks to take the mark off.
pub(crate) fn check(file: &str, prefix: &str) {
    let file: serde_json::Value = serde_json::from_str(file).expect("cases");
    assert_eq!(file["chrome"], "148.0.7778.216");
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let bounds = Bounds { x: 0, y: 0, width: 800, height: 600 };
    let view = engine.create_headless_view(bounds).expect("view");
    let (mut ran, mut wrong) = (0, Vec::new());
    for case in file["cases"].as_array().expect("cases") {
        let text = |key: &str| case[key].as_str().unwrap_or_default().to_string();
        let name = text("name");
        if !name.starts_with(prefix) {
            continue;
        }
        ran += 1;
        engine.load_html(view, &text("html")).expect("load");
        let got = engine.execute_script(view, &format!("String({})", text("js"))).expect("script");
        let got = got.strip_prefix("String(\"").and_then(|g| g.strip_suffix("\")")).unwrap_or(&got).replace("\\\"", "\"");
        let gap = text("gap");
        if !gap.is_empty() {
            if same(&got, &text("chrome")) {
                wrong.push(format!("{name} is right now: take its gap off ({gap})"));
            }
        } else if !same(&got, &text("chrome")) {
            wrong.push(format!("{name}\n    got    {got}\n    chrome {}", text("chrome")));
        }
    }
    assert!(ran > 0, "no case named {prefix}*");
    assert!(wrong.is_empty(), "{} of {ran} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// Equal text, where a number may differ by 0.5.
fn same(a: &str, b: &str) -> bool {
    let split = |s: &str| -> Vec<(String, Option<f32>)> {
        let mut out: Vec<(String, Option<f32>)> = Vec::new();
        let mut number = false;
        for c in s.chars() {
            let part = c.is_ascii_digit() || c == '.' || c == '-';
            if out.is_empty() || part != number {
                out.push((String::new(), None));
            }
            number = part;
            out.last_mut().expect("pushed").0.push(c);
        }
        out.into_iter().map(|(t, _)| { let n = t.parse().ok(); (t, n) }).collect()
    };
    let (a, b) = (split(a), split(b));
    a.len() == b.len()
        && a.iter().zip(&b).all(|(x, y)| match (x.1, y.1) {
            (Some(x), Some(y)) => (x - y).abs() <= 0.5,
            _ => x.0 == y.0,
        })
}
