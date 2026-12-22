//! A node moves between a page and its same-origin frame (FRAME-ADOPTION): Chrome for Testing
//! 148.0.7778.216's answers, tools/parity_oracle/frame_adopt_cases.json.

use super::*;
use crate::script_net_tests::serve_routes;

/// The cases a later slice is for (docs/design/FRAME_ADOPTION.md). They must differ until then (one that
/// passes comes off this list), and must leave both documents whole.
const LATER: &[&str] = &[
    "listeners and handlers", "an inline handler", "form state", "live lists", "a range in the frame",
    "a range wholly inside what moves", "mutation observers", "a custom element",
    "the page's own definition does not apply", "a shadow tree", "a script that has not run runs in the page",
    "a style element", "a canvas", "focus",
];

#[test]
fn a_node_moves_between_a_page_and_its_frame_as_in_chrome() {
    let cases: serde_json::Value = serde_json::from_str(include_str!("../../../../tools/parity_oracle/frame_adopt_cases.json")).unwrap();
    let mut wrong = Vec::new();
    for case in cases["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut routes = vec![("/", "text/html", case["page"].as_str().unwrap().to_string())];
        for (path, body) in case["routes"].as_object().unwrap() {
            routes.push((&*Box::leak(path.clone().into_boxed_str()), "text/html", body.as_str().unwrap().to_string()));
        }
        let server = serve_routes(routes);
        let config = EngineConfig { nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() };
        let mut engine = Engine::new(config).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
        let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(engine.load_url(view, url)).expect("load_url");
        let turns = |engine: &mut Engine| {
            for _ in 0..10 {
                rt.block_on(engine.pump_live(view, 20));
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        turns(&mut engine);
        // The frame, for the check at the end: a case may remove it.
        let _ = engine.execute_script(view, "var theFrame = f.contentDocument;");
        let ran = engine.execute_script(view, case["run"].as_str().unwrap());
        turns(&mut engine);
        let mut ask = |script: &str| {
            let got = engine.execute_script(view, script).unwrap_or_else(|e| format!("threw {e}"));
            got.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&got).to_string()
        };
        let got = match ran {
            Ok(_) => ask(case["read"].as_str().unwrap()),
            Err(e) => format!("threw {e}"),
        };
        let want = case["expect"].as_str().unwrap();
        if (got == want) == LATER.contains(&name) {
            wrong.push(format!("{name}\n  chrome {want}\n  ours   {got}"));
        }
        // Every node is its parent's child, in one document.
        let whole = ask(
            "(function () { function ok(n, d) { for (var c = n.firstChild; c; c = c.nextSibling) if (c.parentNode !== n || c.ownerDocument !== d || !ok(c, d)) return false; return true; } \
              return String(!!document.body && ok(document, document) && ok(theFrame, theFrame)); })()",
        );
        if whole != "true" {
            wrong.push(format!("{name}\n  a document is not whole after it: {whole}"));
        }
    }
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}
