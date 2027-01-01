//! Cookies, `localStorage`, `sessionStorage` and `storage` events of a page and its frames: Chrome for Testing
//! 148.0.7778.216's answers (tools/parity_oracle/frame_site_data_cases.json, by frame_page_log.mjs).

use super::*;
use crate::script_net_tests::serve_routes;

/// What we answer differently, and why.
const DIFFERENT: &[(&str, &str)] = &[
    // A sandboxed frame shows no document here, so nothing in it can ask.
    ("a sandboxed frame has none", ""),
    // A frame a script makes hears what is written after that script: it has its view from then on. In Chrome it hears
    // all that script wrote, before it was made too ("I:q,,2|I:k,,0|I:k,0,1|I:k,1,3"; "I:k,,1"; "J:k,,1").
    ("a frame made, listened in and written past in one script", "I:k,1,3"),
    ("the same with a listener added after the write", ""),
    ("two frames made in one script, one writes", ""),
];

/// A page with a frame at /c.html, and its server.
fn rig(page: &str) -> (Engine, tokio::runtime::Runtime, Url, crate::script_net_tests::Server) {
    let server = serve_routes(vec![("/", "text/html", page.to_string()), ("/c.html", "text/html", "<!doctype html><p>c".to_string())]);
    let config = EngineConfig { nested_contexts: true, frame_spares: true, post_load_requests_live: true, ..EngineConfig::default() };
    let engine = Engine::new(config).expect("engine");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    (engine, rt, url, server)
}

fn open(engine: &mut Engine, rt: &tokio::runtime::Runtime, url: &Url) -> EngineViewId {
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    rt.block_on(engine.load_url(view, url.clone())).expect("load_url");
    (0..10).for_each(|_| drop(rt.block_on(engine.pump_live(view, 20))));
    view
}

const WITH_FRAME: &str = "<!doctype html><body><iframe id=f src=/c.html></iframe>";

/// The page's event waits for the page's next turn, which is due at once then, and only then.
#[test]
fn a_write_in_a_frames_timer_asks_for_the_pages_next_turn() {
    let (mut engine, rt, url, _server) = rig(WITH_FRAME);
    let view = open(&mut engine, &rt, &url);
    let run = "window.heard = 0; addEventListener('storage', function () { heard++; });
        f.contentWindow.eval(\"setTimeout(function () { localStorage.setItem('k', '1'); }, 60)\")";
    engine.execute_script(view, run).expect("run");
    let heard = |engine: &mut Engine| engine.execute_script(view, "String(heard)").unwrap().contains('1');
    let mut turns = Vec::new();
    while turns.len() < 20 {
        let out = rt.block_on(engine.pump_live(view, 20));
        let wrote = engine.execute_script(view, "String(localStorage.getItem('k'))").unwrap().contains('1');
        turns.push(out.next_timer_ms);
        if wrote {
            break;
        }
        assert_ne!(out.next_timer_ms, Some(0), "nothing waits before the write: {turns:?}");
    }
    assert_eq!(turns.last(), Some(&Some(0)), "the event waits: {turns:?}");
    let next = rt.block_on(engine.pump_live(view, 1));
    assert!(heard(&mut engine));
    assert_ne!(next.next_timer_ms, Some(0), "nothing waits any more");
}

#[test]
fn a_frames_session_storage_is_its_tabs() {
    let (mut engine, rt, url, _server) = rig(WITH_FRAME);
    let (one, other) = (open(&mut engine, &rt, &url), open(&mut engine, &rt, &url));
    let listen = "window.log = []; [window, f.contentWindow].forEach(function (w, i) {
        w.addEventListener('storage', function (e) { log.push(i + e.key); }); });";
    engine.execute_script(other, listen).expect("listen");
    engine.execute_script(one, "f.contentWindow.sessionStorage.setItem('s', '1'); f.contentWindow.localStorage.setItem('l', '2')").expect("write");
    (0..4).for_each(|_| drop(rt.block_on(engine.pump_live(other, 20))));
    let read = "String([log.sort().join(), f.contentWindow.sessionStorage.getItem('s'), sessionStorage.length, f.contentWindow.localStorage.getItem('l')].join(' '))";
    assert_eq!(engine.execute_script(other, read).unwrap(), "String(\"0l,1l  0 2\")");
    assert_eq!(engine.execute_script(one, "String(sessionStorage.getItem('s'))").unwrap(), "String(\"1\")", "its own tab has it");
}

/// A page without an origin has nothing to share: what it and its blank frame write goes nowhere else.
#[test]
fn a_blank_frame_in_a_page_without_an_origin_has_no_sites_data() {
    let (mut engine, rt, url, _server) = rig(WITH_FRAME);
    let bare = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    engine.load_html(bare, "<!doctype html><body><iframe id=f></iframe>").expect("load_html");
    (0..4).for_each(|_| drop(rt.block_on(engine.pump_live(bare, 20))));
    let run = "var w = f.contentWindow; w.document.cookie = 'z=1';
        try { w.localStorage.setItem('k', '1') } catch (e) {} try { w.sessionStorage.setItem('k', '1') } catch (e) {}
        String(w.document.cookie)";
    assert_eq!(engine.execute_script(bare, run).unwrap(), "String(\"\")");
    let site = open(&mut engine, &rt, &url);
    let read = "String([localStorage.length, f.contentWindow.sessionStorage.length, document.cookie].join())";
    assert_eq!(engine.execute_script(site, read).unwrap(), "String(\"0,0,\")");
}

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
