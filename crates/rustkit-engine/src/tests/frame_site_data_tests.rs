//! Cookies, `localStorage`, `sessionStorage` and `storage` events of a page and its frames: Chrome for Testing
//! 148.0.7778.216's answers (tools/parity_oracle/frame_site_data_cases.json, by frame_page_log.mjs).

use super::*;
use crate::script_net_tests::serve_routes;

/// What we answer differently, and why.
const DIFFERENT: &[(&str, &str)] = &[
    // A sandboxed frame shows no document here, so nothing in it can ask.
    ("a sandboxed frame has none", ""),
];

#[test]
fn a_frame_has_its_sites_cookies_and_storage() {
    let cases: serde_json::Value = serde_json::from_str(include_str!("../../../../tools/parity_oracle/frame_site_data_cases.json")).unwrap();
    let mut wrong = Vec::new();
    for case in cases["cases"].as_array().unwrap() {
        let mut routes = vec![("/", "text/html", case["page"].as_str().unwrap().to_string())];
        for (path, body) in case["routes"].as_object().unwrap() {
            routes.push((&*Box::leak(path.clone().into_boxed_str()), "text/html", body.as_str().unwrap().to_string()));
        }
        let server = serve_routes(routes);
        let config = EngineConfig { nested_contexts: true, frame_spares: true, post_load_requests_live: true, ..EngineConfig::default() };
        let mut engine = Engine::new(config).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
        // The cases share nothing: each server has a port, and so an origin, of its own; cookies go by host.
        engine.clear_cookies();
        let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
        let jar = engine.loader.cookie_jar().expect("a jar");
        for cookie in case["cookies"].as_array().into_iter().flatten() {
            jar.set(&url, cookie.as_str().unwrap(), rustkit_http::CookieSource::Http, rustkit_http::SiteAccess::SameSite);
        }
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(engine.load_url(view, url)).expect("load_url");
        let mut turns = |engine: &mut Engine| {
            for _ in 0..10 {
                rt.block_on(engine.pump_live(view, 20));
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        turns(&mut engine);
        // One script, or several with the documents' reaction in between.
        let runs = match &case["run"] {
            serde_json::Value::Array(runs) => runs.iter().filter_map(|run| run.as_str()).collect(),
            run => run.as_str().into_iter().collect::<Vec<_>>(),
        };
        let mut threw = String::new();
        for run in runs {
            if let Err(e) = engine.execute_script(view, run) {
                threw = format!(" (a script threw {e})");
            }
            turns(&mut engine);
        }
        let read = format!("String({})", case["read"].as_str().unwrap());
        let got = engine.execute_script(view, &read).unwrap_or_else(|e| format!("threw {e}"));
        let got = got.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&got).to_string();
        let name = case["name"].as_str().unwrap();
        let want = DIFFERENT.iter().find(|(case, _)| *case == name).map_or(case["expect"].as_str().unwrap(), |(_, ours)| ours);
        if got != want {
            wrong.push(format!("{name}\n  want {want}\n  got  {got}{threw}"));
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}
