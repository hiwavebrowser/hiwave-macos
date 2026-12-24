//! Diagnosis only: small cases of the layout faults seen on github.com, beside Chrome 148.
use super::*;

fn run(file: &str, script: &str) {
    let data: serde_json::Value = serde_json::from_str(file).expect("case file");
    let cases = data["cases"].as_array().expect("cases");
    let mut wrong = Vec::new();
    for case in cases {
        let (name, chrome) = (case["name"].as_str().unwrap(), case["chrome_boxes"].as_str().unwrap());
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
        engine.load_html(view, case["html"].as_str().unwrap()).expect("load_html");
        let got = engine.execute_script(view, script).expect("script");
        let got = got.trim_start_matches("String(\"").trim_end_matches("\")").to_string();
        if got != chrome {
            wrong.push(format!("{name}:\n  rustkit {got}\n  chrome  {chrome}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} wrong\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

#[test]
fn github_trace_boxes() {
    run(
        include_str!("../../../../tools/parity_oracle/github_layout_cases.json"),
        "Array.prototype.map.call(document.querySelectorAll('[id]'), function (e) {\
         var r = e.getBoundingClientRect();\
         return e.id + ':' + Math.round(r.left) + ':' + Math.round(r.top) + ':' + Math.round(r.width) + ':' + Math.round(r.height);\
         }).join(' ')",
    );
}

#[test]
fn github_trace_edge_spaces() {
    let file = include_str!("../../../../tools/parity_oracle/inline_edge_space_cases.json");
    let data: serde_json::Value = serde_json::from_str(file).unwrap();
    run(file, data["expr"].as_str().unwrap());
}
