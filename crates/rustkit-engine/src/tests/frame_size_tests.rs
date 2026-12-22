//! A frame's viewport is its iframe's content box, from its first script on and after every change, and
//! nothing of a frame reaches the window by itself. The numbers are Chrome for Testing 148.0.7778.216's
//! (tools/parity_oracle/frame_size_cases.json, by frame_page_log.mjs).

use super::*;
use crate::script_net_tests::serve_routes;

/// The oracle's page of `case` in the engine, with frames on: what `read` gives once it settles.
fn read_case(cases: &serde_json::Value, case: &serde_json::Value) -> String {
    let (mut engine, view, rt, _server) = open_case(cases, case, |config| {
        let mut engine = Engine::new(config).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("view");
        (engine, view)
    });
    let mut turns = |engine: &mut Engine, count: usize| {
        for _ in 0..count {
            rt.block_on(engine.pump_live(view, 20));
        }
    };
    turns(&mut engine, 6);
    if let Some(run) = case["run"].as_str() {
        engine.execute_script(view, run).expect("run");
        turns(&mut engine, 8);
    }
    let read = format!("String({})", case["read"].as_str().unwrap());
    let got = engine.execute_script(view, &read).unwrap_or_else(|e| format!("threw {e}"));
    got.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&got).to_string()
}

fn open_case(
    cases: &serde_json::Value,
    case: &serde_json::Value,
    build: fn(EngineConfig) -> (Engine, EngineViewId),
) -> (Engine, EngineViewId, tokio::runtime::Runtime, crate::script_net_tests::Server) {
    let mut routes = vec![("/", "text/html", case["page"].as_str().unwrap().to_string())];
    for (path, body) in cases["routes"].as_object().unwrap() {
        let path: &'static str = Box::leak(path.clone().into_boxed_str());
        routes.push((path, "text/html", body.as_str().unwrap().to_string()));
    }
    let server = serve_routes(routes);
    let config = EngineConfig { nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() };
    let (mut engine, view) = build(config);
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    (engine, view, rt, server)
}

fn cases() -> serde_json::Value {
    serde_json::from_str(include_str!("../../../../tools/parity_oracle/frame_size_cases.json")).unwrap()
}

#[test]
fn a_frames_viewport_is_its_iframes_content_box() {
    let cases = cases();
    let wrong: Vec<String> = cases["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|case| {
            let got = read_case(&cases, case);
            let want = case["expect"].as_str().unwrap();
            (got != want).then(|| format!("{}\n  chrome {want}\n  ours   {got}", case["name"]))
        })
        .collect();
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), cases["cases"].as_array().unwrap().len(), wrong.join("\n"));
}

/// On the content thread a view's commit is what the window shows and its title is the tab's: a frame's
/// document sends neither.
#[test]
fn a_frames_commits_and_title_do_not_reach_the_window() {
    let cases = cases();
    let mut case = cases["cases"][0].clone();
    case["page"] = "<!doctype html><title>page</title><body><iframe id=f src=/c.html></iframe></body>".into();
    // As the app's content thread: the window presents, this engine only commits.
    let mut opened = open_case(&cases, &case, |config| {
        let builder = EngineBuilder::new().nested_contexts(true).post_load_requests_live(config.post_load_requests_live);
        let mut engine = builder.build_page(std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0))).expect("page engine");
        let view = engine.create_page_view(Bounds::new(0, 0, 800, 600)).expect("page view");
        (engine, view)
    });
    let (engine, view, rt) = (&mut opened.0, opened.1, &opened.2);
    let mut events = engine.take_event_receiver().expect("events");
    for _ in 0..6 {
        rt.block_on(engine.pump_live(view, 20));
    }
    engine
        .execute_script(view, "var d = document.getElementById('f').contentDocument; d.title = 'frame'; d.body.textContent = 'x'; 1")
        .unwrap();
    for _ in 0..4 {
        rt.block_on(engine.pump_live(view, 20));
    }
    engine.execute_script(view, "document.title = 'page 2'; 1").unwrap();
    rt.block_on(engine.pump_live(view, 20));
    let (mut titles, mut sizes) = (Vec::new(), Vec::new());
    while let Ok(event) = events.try_recv() {
        match event {
            EngineEvent::TitleChanged { title, .. } => titles.push(title),
            EngineEvent::FrameCommitted(commit) => sizes.push(commit.laid_out_for),
            _ => {}
        }
    }
    assert!(!sizes.is_empty(), "the page committed nothing");
    assert!(sizes.iter().all(|s| *s == (800, 600)), "a frame's document was committed to the window: {sizes:?}");
    assert_eq!(titles.last().map(String::as_str), Some("page 2"));
    assert!(!titles.iter().any(|t| t == "frame"), "a frame's title went to the tab: {titles:?}");
}

/// A frame hidden after it was shown has a 0x0 viewport and goes on: its script runs and measures, and it is
/// itself again when shown.
#[test]
fn a_hidden_frame_is_0x0_and_goes_on() {
    let cases = cases();
    let mut case = cases["cases"][0].clone();
    case["page"] = "<!doctype html><body><iframe id=f src=/c.html style='width:300px;height:200px;border:0'></iframe></body>".into();
    let (mut engine, view, rt, _server) = open_case(&cases, &case, |config| {
        let mut engine = Engine::new(config).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("view");
        (engine, view)
    });
    let mut step = |script: &str| {
        let got = engine.execute_script(view, &format!("var f = document.getElementById('f'), w = f.contentWindow; {script}")).unwrap_or_else(|e| format!("threw {e}"));
        for _ in 0..6 {
            rt.block_on(engine.pump_live(view, 20));
        }
        got
    };
    step("1");
    step("var d = w.document; d.body.innerHTML = '<div id=e style=\"width:50%;height:50vh;animation:a 1s infinite\">x</div><canvas id=c width=0 height=0></canvas><style>@keyframes a{to{opacity:0}}</style>'; 1");
    step("f.style.display = 'none'; 1");
    let size = "String([w.innerWidth, w.innerHeight, w.sizes.length, w.document.getElementById('e').offsetWidth])";
    let hidden = step(size);
    assert!(hidden.starts_with("String(\"0,0,2,0"), "{hidden}");
    step("w.setTimeout(function () { w.late = w.document.getElementById('e').getBoundingClientRect().height; }, 0); 1");
    assert_eq!(step("String(w.late)"), "String(\"0\")");
    step("f.style.display = ''; 1");
    let shown = step(size);
    assert!(shown.starts_with("String(\"300,200,3,"), "{shown}");
}

/// A frame taller than any texture the GPU makes (8192 px) is a frame like another: it has none of its own.
#[test]
fn a_frame_larger_than_a_texture_has_none() {
    let cases = cases();
    let mut case = cases["cases"][0].clone();
    case["page"] = "<!doctype html><body style='margin:0'><iframe id=f src=/c.html style='width:300px;height:200px;border:0'></iframe></body>".into();
    let (mut engine, view, rt, _server) = open_case(&cases, &case, |config| {
        let mut engine = Engine::new(config).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("view");
        (engine, view)
    });
    for script in ["1", "document.getElementById('f').style.height = '10000px'; 1"] {
        engine.execute_script(view, script).unwrap();
        for _ in 0..6 {
            rt.block_on(engine.pump_live(view, 20));
        }
    }
    let size = engine.execute_script(view, "var w = document.getElementById('f').contentWindow; w.innerWidth + 'x' + w.innerHeight").unwrap();
    assert_eq!(size, "String(\"300x10000\")");
    let frame = engine.views[&view].frames.values().next().expect("the frame").view;
    let host = engine.views[&frame].viewhost_id;
    let texture = engine.presenter.as_ref().expect("a presenter").surface_size(host);
    assert!(texture.is_err(), "the frame has a texture of its own: {texture:?}");
}
