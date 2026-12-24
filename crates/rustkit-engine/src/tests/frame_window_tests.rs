//! `window.length`, `window[i]`, `frames[name]` and what is left of a removed frame's window: Chrome for
//! Testing 148.0.7778.216's answers (tools/parity_oracle/frame_window_cases.json, by frame_page_log.mjs).

use super::*;
use crate::script_net_tests::serve_routes;

#[test]
fn a_page_reaches_its_frames_by_index_and_by_name() {
    let cases: serde_json::Value = serde_json::from_str(include_str!("../../../../tools/parity_oracle/frame_window_cases.json")).unwrap();
    let mut wrong = Vec::new();
    for case in cases["cases"].as_array().unwrap() {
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
        let mut turns = |engine: &mut Engine| {
            for _ in 0..10 {
                rt.block_on(engine.pump_live(view, 20));
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        turns(&mut engine);
        if let Some(run) = case["run"].as_str() {
            engine.execute_script(view, run).expect("run");
            turns(&mut engine);
        }
        let read = format!("String({})", case["read"].as_str().unwrap());
        let got = engine.execute_script(view, &read).unwrap_or_else(|e| format!("threw {e}"));
        let got = got.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&got).to_string();
        let want = case["expect"].as_str().unwrap();
        if got != want {
            wrong.push(format!("{}\n  chrome {want}\n  ours   {got}", case["name"]));
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}
