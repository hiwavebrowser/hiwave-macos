//! `document.fonts` and `FontFace` (CSS Font Loading) against Chrome 148.

use super::*;
use crate::script_net_tests::{serve_byte_routes, Server};
use std::collections::BTreeMap;

const AHEM: &[u8] = include_bytes!("../../../rustkit-text/tests/fixtures/Ahem.ttf");

/// Where HiWave answers otherwise than Chrome, and what.
const KNOWN: &[(&str, &str)] = &[
    // `ascentOverride`, `descentOverride`, `lineGapOverride` and `sizeAdjust` are not applied, so not there.
    (
        "members",
        r#"["constructor,display,family,featureSettings,load,loaded,status,stretch,style,unicodeRange,variant,variationSettings,weight","add,check,clear,delete,entries,forEach,has,keys,load,onloading,onloadingdone,onloadingerror,ready,size,status,values"]"#,
    ),
    // One source is tried, and `local()` finds nothing, as for `@font-face`.
    ("fallbackSrc", r#""THROWS NetworkError: A network error occurred.""#),
    ("local", r#""THROWS NetworkError: A network error occurred.""#),
];

/// Without Core Text the shaper tried has no installed faces, so text drawn from a loaded one is not measured.
const MEASURES: &[&str] = &["ctorUrl", "addUnloaded", "addLoading", "ctorBuffer", "setterMoves", "dataUrl", "newSheet"];

#[derive(serde::Deserialize)]
struct Pinned {
    #[serde(rename = "_page")]
    page: String,
    cases: BTreeMap<String, Case>,
}

#[derive(serde::Deserialize)]
struct Case {
    js: String,
    chrome: serde_json::Value,
    files: Vec<String>,
}

fn font_server(page: String) -> Server {
    let mut routes: Vec<_> = ["/la.ttf", "/lb.ttf", "/dg.ttf", "/tw.ttf", "/new.ttf"]
        .into_iter()
        .map(|path| (path, "font/ttf", AHEM.to_vec()))
        .collect();
    routes.push(("/cors/la.ttf", "font/ttf\r\nAccess-Control-Allow-Origin: *", AHEM.to_vec()));
    routes.push(("/held.ttf", "font/ttf", AHEM.to_vec()));
    routes.push(("/bad.ttf", "font/ttf", b"not a font at all".to_vec()));
    routes.push(("/", "text/html", page.into_bytes()));
    serve_byte_routes(routes)
}

fn font_files(server: &Server) -> Vec<String> {
    server.requests.lock().unwrap().iter().map(|r| r.path.clone()).filter(|p| p.ends_with(".ttf")).collect()
}

/// What each script answers on one page, and the font files it fetches: Chrome 148's answers
/// (`font_loading_chrome148.json`).
#[test]
fn font_loading_answers_as_chrome_148_does() {
    let pinned: Pinned = serde_json::from_str(include_str!("font_loading_chrome148.json")).expect("cases");
    let mut wrong = Vec::new();
    for (name, case) in &pinned.cases {
        if !cfg!(target_os = "macos") && MEASURES.contains(&name.as_str()) {
            continue;
        }
        let (server, other) = (font_server(pinned.page.clone()), font_server(String::new()));
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 1280, height: 800 }).expect("view");
        let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(engine.load_url(view, url)).expect("load");
        let js = case.js.replace("OTHER", &format!("http://127.0.0.1:{}", other.port)).replace("/slow/la.ttf", "/held.ttf");
        let run = format!(
            "globalThis.answer = undefined; (async () => {{ {js} }})()
                .then(v => v === undefined ? null : v, e => 'THROWS ' + e.name + ': ' + e.message)
                .then(v => {{ globalThis.answer = JSON.stringify(v); }}); 0"
        );
        engine.execute_script(view, &run).expect("script");
        let start = std::time::Instant::now();
        let ours = loop {
            rt.block_on(engine.pump_live(view, start.elapsed().as_millis() as u64));
            let answer = engine.execute_script(view, "String(globalThis.answer)").expect("script");
            if answer != "undefined" || start.elapsed() > std::time::Duration::from_secs(5) {
                break answer;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let ours: serde_json::Value = serde_json::from_str(&ours).unwrap_or(ours.into());
        let mut files = font_files(&server);
        files.extend(font_files(&other).into_iter().map(|path| format!("OTHER{path}")));
        files.sort();
        let known = KNOWN.iter().find(|(known, _)| known == name);
        let want = known.map_or(case.chrome.clone(), |(_, ours)| serde_json::from_str(ours).unwrap());
        let mut fetched: Vec<_> = case.files.iter().map(|path| path.replace("/slow/la.ttf", "/held.ttf")).collect();
        fetched.sort();
        if ours != want {
            wrong.push(format!("{name}: {ours}, expected {want}, Chrome {}", case.chrome));
        } else if known.is_none() && files != fetched {
            wrong.push(format!("{name}: fetched {files:?}, Chrome {fetched:?}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {}: {wrong:#?}", wrong.len(), pinned.cases.len());
}

/// Script's faces go with their document.
#[test]
fn a_new_document_has_none_of_the_last_ones_faces() {
    let server = font_server("<!doctype html><p>x".into());
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let size = "document.fonts.size";
    rt.block_on(engine.load_url(view, url.clone())).expect("load");
    assert_eq!(engine.execute_script(view, size).unwrap(), "0");
    engine.execute_script(view, "document.fonts.add(new FontFace('A', 'url(/la.ttf)')); 0").unwrap();
    assert_eq!(engine.execute_script(view, size).unwrap(), "1");
    let states = |engine: &Engine| engine.views[&view].lay.font_faces.borrow().states(&engine.lctx.font_loader).len();
    assert_eq!(states(&engine), 1);
    rt.block_on(engine.load_url(view, url)).expect("load");
    assert_eq!((states(&engine), engine.execute_script(view, size).unwrap().as_str()), (0, "0"));
}
