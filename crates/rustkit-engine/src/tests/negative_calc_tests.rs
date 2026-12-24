//! Negative `calc()` with a variable, as GitHub's menu links write it
//! (`margin: calc(-1 * var(--base-size-12))`), in margin, inset,
//! letter-spacing, text-indent and translate; padding still refuses negative
//! values. Expected values are the pinned Chromium's answers on this same
//! page, written into `tools/parity_oracle/negative_calc_cases.json` by
//! `negative_calc_log.mjs`. Run by the rustkit-engine suite (headless).

use super::*;

const CASES: &str = include_str!("../../../../tools/parity_oracle/negative_calc_cases.json");

/// The same page as `negative_calc_log.mjs` builds.
fn page_of(cases: &[serde_json::Value]) -> String {
    let rules: Vec<String> = cases.iter().map(|c| format!("#{}{{{}}}", c["id"].as_str().unwrap(), c["decl"].as_str().unwrap())).collect();
    let divs: String = cases.iter().map(|c| format!("<div class=w><div id={} class=box></div></div>", c["id"].as_str().unwrap())).collect();
    format!(
        "<!doctype html><style>:root{{--s:12px;--r:.75rem}}body{{margin:0}}.w{{padding:20px;width:200px}}.box{{width:100px;height:10px}}\n{}</style><body>{divs}</body>",
        rules.join("\n")
    )
}

fn eval(engine: &mut Engine, id: EngineViewId, script: &str) -> String {
    let value = engine.execute_script(id, script).expect("script");
    let inner = value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value);
    inner.replace("\\\"", "\"").replace("\\\\", "\\")
}

/// Reads that do not match Chrome yet, with the reason. One that starts to
/// match fails the test, so the list cannot go stale.
const GAPS: &[(&str, &str)] = &[
    // getComputedStyle has no `text-indent` (it answers ""), whatever the value.
    ("ti", "text-indent"),
];

#[test]
fn negative_calc_with_a_variable_matches_chrome() {
    let doc: serde_json::Value = serde_json::from_str(CASES).expect("cases");
    assert_eq!(doc["oracle"], "148.0.7778.216");
    let cases = doc["cases"].as_array().expect("cases").clone();
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 400, 300)).expect("view");
    engine.load_html(id, &page_of(&cases)).expect("load");
    let mut wrong = Vec::new();
    let mut gaps_that_pass = Vec::new();
    for c in &cases {
        let name = c["id"].as_str().unwrap();
        for (prop, chrome) in c["read"].as_array().unwrap().iter().zip(c["chrome"].as_array().expect("measured")) {
            let (prop, chrome) = (prop.as_str().unwrap(), chrome.as_str().unwrap());
            let script = if prop == "rect" {
                format!("(function(){{var r=document.getElementById('{name}').getBoundingClientRect();return [r.x,r.y+window.scrollY,r.width,r.height].map(Math.round).join(',')}})()")
            } else {
                format!("getComputedStyle(document.getElementById('{name}')).getPropertyValue('{prop}')")
            };
            let read = eval(&mut engine, id, &script);
            match (read == chrome, GAPS.contains(&(name, prop))) {
                (false, false) => wrong.push(format!("{name} ({}) {prop}: {read:?}, Chrome {chrome:?}", c["decl"].as_str().unwrap())),
                (true, true) => gaps_that_pass.push(format!("{name} {prop}")),
                _ => {}
            }
        }
    }
    assert!(wrong.is_empty(), "{} reads differ from Chrome:\n{}", wrong.len(), wrong.join("\n"));
    assert!(gaps_that_pass.is_empty(), "listed as gaps but now match Chrome: {gaps_that_pass:?}");
}
