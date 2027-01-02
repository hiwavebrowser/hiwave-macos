//! Which font file an `@font-face` `src` list asks the network for, against
//! what the pinned Chrome requests for the same page
//! (tools/parity_oracle/font_face_src_cases.json, written by
//! font_face_src_log.mjs): a source whose `format()` or `tech()` the loader
//! cannot use is skipped for the next one, and a source that gives no font is
//! followed by the next. The server answers as the one Chrome was asked on.

use super::error_page_script_tests::engine;
use super::*;
use crate::script_net_tests::{serve_byte_routes, Server};

fn cases() -> Vec<serde_json::Value> {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/font_face_src_cases.json")).unwrap();
    assert_eq!(data["chrome_version"].as_str(), Some("148.0.7778.216"));
    data["cases"].as_array().unwrap().clone()
}

/// The site font_face_src_log.mjs serves Chrome: `/case/<n>` is case n's page (the rule and a paragraph in its
/// family), a path that ends in a font's extension is that font (Ahem), and any other path is bytes that are no
/// font, so a second request is a source tried after one that gave none.
fn site(cases: &[serde_json::Value]) -> Server {
    let font = |name: &str| std::fs::read(format!("{}/../rustkit-text/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let (ttf, woff, woff2) = (font("Ahem.ttf"), font("Ahem.woff"), font("Ahem.woff2"));
    let mut routes: Vec<(&'static str, &'static str, Vec<u8>)> = Vec::new();
    for (n, case) in cases.iter().enumerate() {
        let rule = match case["css"].as_str() {
            Some(css) => css.to_string(),
            None => format!("font-family: T; src: {};", case["src"].as_str().unwrap()),
        };
        let page = format!("<!doctype html><html><head><style>@font-face {{ {rule} }} p {{ font-family: T; }}</style></head><body><p>text</p></body></html>");
        routes.push((Box::leak(format!("/case/{n}").into_boxed_str()), "text/html", page.into_bytes()));
    }
    for path in ["/a.ttf", "/a.otf", "/a.woff", "/a.woff2", "/b.woff", "/b.woff2", "/b).woff"] {
        let bytes = match path.rsplit('.').next() {
            Some("woff2") => &woff2,
            Some("woff") => &woff,
            _ => &ttf,
        };
        routes.push((path, "application/octet-stream", bytes.clone()));
    }
    for path in ["/a", "/b", "/a.bin", "/a.eot", "/a.eot?", "/a.svg", "/a.ttc", "/a.xyz"] {
        routes.push((path, "application/octet-stream", b"not a font".to_vec()));
    }
    serve_byte_routes(routes)
}

#[test]
fn the_font_requested_for_a_src_list_is_the_one_chrome_requests() {
    let cases = cases();
    assert!(cases.len() >= 51, "the case file lost cases: {}", cases.len());
    let (mut wrong, mut gaps) = (Vec::new(), 0);
    let server = site(&cases);
    for (n, case) in cases.iter().enumerate() {
        let name = case["name"].as_str().unwrap();
        let chrome = case["chrome"].as_str().expect("run font_face_src_log.mjs --write");
        // A case with a `gap` is a known difference, pinned by its `engine`
        // answer so that it closes on purpose.
        let expected = match case.get("gap") {
            Some(_) => {
                gaps += 1;
                case["engine"].as_str().expect("a gap names the engine's answer")
            }
            None => chrome,
        };
        let (mut engine, view, rt) = engine();
        let page = format!("/case/{n}");
        let before = server.requests.lock().unwrap().len();
        let url = Url::parse(&format!("http://127.0.0.1:{}{page}", server.port)).unwrap();
        rt.block_on(engine.load_url(view, url)).expect("page");
        let fonts: Vec<String> =
            server.requests.lock().unwrap()[before..].iter().map(|r| r.path.clone()).filter(|target| *target != page).collect();
        let ours = fonts.join(" ");
        if ours != expected {
            wrong.push(format!("{name}\n    chrome: [{chrome}]\n    ours:   [{ours}]"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} cases differ from Chrome:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
    assert_eq!(gaps, 0, "there was no known difference left");
}

/// As the app runs (no load waits for a font): the requests a rule makes once the page has been pumped, and how
/// many of the view's faces failed.
fn live(src: &str) -> (Vec<String>, usize) {
    let case = serde_json::json!({ "src": src });
    let server = site(std::slice::from_ref(&case));
    let config = EngineConfig { post_load_requests_live: true, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let url = Url::parse(&format!("http://127.0.0.1:{}/case/0", server.port)).unwrap();
    rt.block_on(engine.load_url(view, url)).expect("page");
    for _ in 0..200 {
        rt.block_on(engine.pump_live(view, 16));
        std::thread::sleep(std::time::Duration::from_millis(3));
        if engine.views[&view].fonts_in_flight.is_empty() && engine.views[&view].live_fonts.is_empty() {
            break;
        }
    }
    assert!(engine.views[&view].fonts_in_flight.is_empty(), "a font is still being fetched");
    let fonts = server.requests.lock().unwrap().iter().map(|r| r.path.clone()).filter(|path| path != "/case/0").collect();
    let failed = engine.views.get_mut(&view).unwrap().fonts_failed.get_mut().len();
    (fonts, failed)
}

/// The order of Chrome's recorded case (`/a.bin /b.woff2`), on the fetch the app uses, with the neighbours the
/// recording has no case for: a source that is not there, a first source that is a font, and a list with none.
#[test]
fn a_running_page_tries_a_rules_sources_in_order_until_one_is_a_font() {
    let asked = |list: &[&str]| list.iter().map(|path| path.to_string()).collect::<Vec<_>>();
    // No font at the first address (200, bytes that are none): the second is asked for, and the face is there.
    assert_eq!(live("url(/a.bin), url(/b.woff2) format(\"woff2\")"), (asked(&["/a.bin", "/b.woff2"]), 0));
    // Nothing at the first address (404).
    assert_eq!(live("url(/gone.ttf), url(/a.ttf)"), (asked(&["/gone.ttf", "/a.ttf"]), 0));
    // The first is a font: the ones after it are never asked for.
    assert_eq!(live("url(/a.woff2), url(/b.woff), url(/a.ttf)"), (asked(&["/a.woff2"]), 0));
    // None is a font: each is asked for once, in order, and the face has failed.
    assert_eq!(live("url(/a.bin), url(/gone.ttf), url(/a.xyz)"), (asked(&["/a.bin", "/gone.ttf", "/a.xyz"]), 1));
}
