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

/// What the last of some pages of one site asks the server for, opened one after the other in one engine, and
/// how many of its faces failed. `live` is the fetch the app uses; otherwise the one a load waits for.
fn last_page(live: bool, routes: Vec<(&'static str, &'static str, Vec<u8>)>, pages: &[&str]) -> (String, usize) {
    let server = serve_byte_routes(routes);
    let config = EngineConfig { post_load_requests_live: live, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 300, height: 200 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let mut asked = String::new();
    for page in pages {
        let before = server.requests.lock().unwrap().len();
        let url = Url::parse(&format!("http://127.0.0.1:{}{page}", server.port)).unwrap();
        rt.block_on(engine.load_url(view, url)).expect("page");
        for _ in 0..200 {
            if !live || (engine.views[&view].fonts_in_flight.is_empty() && engine.views[&view].live_fonts.is_empty()) {
                break;
            }
            rt.block_on(engine.pump_live(view, 16));
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        assert!(engine.views[&view].fonts_in_flight.is_empty(), "{page}: a font is still being fetched");
        let fonts: Vec<String> =
            server.requests.lock().unwrap()[before..].iter().map(|r| r.path.clone()).filter(|path| path != *page).collect();
        asked = fonts.join(" ");
    }
    let failed = engine.views.get_mut(&view).unwrap().fonts_failed.get_mut().len();
    (asked, failed)
}

/// The pages of docs/diagnostics/2027-01-02/font_sources/chrome.mjs, and what Chrome 148.0.7778.216 asked its
/// server for on the second page of each pair (cft148.json).
fn paired_pages() -> (Vec<(&'static str, &'static str, Vec<u8>)>, serde_json::Value) {
    let font = |name: &str| std::fs::read(format!("{}/../rustkit-text/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let page = |rule: &str| {
        format!("<!doctype html><html><head><style>@font-face {{ font-family: T; src: {rule}; }} p {{ font: 20px T; }}</style></head><body><p id=\"p\">text</p></body></html>").into_bytes()
    };
    let routes = vec![
        ("/one.html", "text/html", page("url(/a.bin), url(/a.woff2)")),
        ("/two.html", "text/html", page("url(/a.bin), url(/b.woff)")),
        ("/x/p.html", "text/html", page("url(f.ttf)")),
        ("/y/p.html", "text/html", page("url(f.ttf)")),
        (
            "/both.html",
            "text/html",
            b"<!doctype html><html><head><style>@font-face { font-family: T; font-weight: 400; src: url(/a.bin), url(/a.woff2); } @font-face { font-family: T; font-weight: 700; src: url(/a.bin), url(/b.woff); } p { font: 20px T; } b { font: bold 20px T; }</style></head><body><p id=\"p\">text <b>bold</b></p></body></html>".to_vec(),
        ),
        ("/a.bin", "application/octet-stream", b"not a font".to_vec()),
        ("/a.woff2", "application/octet-stream", font("Ahem.woff2")),
        ("/b.woff", "application/octet-stream", font("Ahem.woff")),
        ("/x/f.ttf", "application/octet-stream", font("Ahem.ttf")),
        ("/y/f.ttf", "application/octet-stream", font("Ahem.ttf")),
    ];
    let chrome: serde_json::Value =
        serde_json::from_str(include_str!("../../../../docs/diagnostics/2027-01-02/font_sources/cft148.json")).unwrap();
    assert_eq!(chrome["chrome"].as_str(), Some("148.0.7778.216"));
    (routes, chrome)
}

/// A face is the font its own list of sources gives: a page whose rule is like another page's up to its first
/// source, or is written alike in another directory, asks for its own files, as Chrome does. (Chrome's third
/// pair, one page opened twice, is not compared: it asks its server again, and a font this engine already holds
/// for the same list is not fetched twice.)
#[test]
fn a_page_gets_the_font_of_its_own_sources_when_another_page_shares_some() {
    for live in [false, true] {
        let (_, chrome) = paired_pages();
        let mut compared = 0;
        for pair in chrome["pairs"].as_array().unwrap() {
            let (first, second) = (pair["pages"][0].as_str().unwrap(), pair["pages"][1].as_str().unwrap());
            if first == second {
                continue;
            }
            assert_eq!((pair["status"][1].as_str(), pair["check"][1].as_bool()), (Some("loaded"), Some(true)), "the recording");
            let (routes, _) = paired_pages();
            assert_eq!(
                last_page(live, routes, &[first, second]),
                (pair["asked"][1].as_str().unwrap().to_string(), 0),
                "{first} then {second} (live {live})"
            );
            compared += 1;
        }
        assert_eq!(compared, 2, "pairs of the recording");
    }
}

/// Two rules of one page that share their first source only are two faces, each with the font of its own list.
/// Chrome asks for the shared address once (`/a.bin /a.woff2 /b.woff`); this engine asks once for each rule
/// that names it, which is the difference pinned here.
#[test]
fn two_rules_of_a_page_that_share_their_first_source_each_get_their_own_font() {
    const SHARED_SOURCE_ASKED_PER_RULE: &str = "/a.bin /a.bin /a.woff2 /b.woff";
    for live in [false, true] {
        let (routes, chrome) = paired_pages();
        assert_eq!(chrome["both"]["asked"].as_str(), Some("/a.bin /a.woff2 /b.woff"), "the recording");
        assert_eq!(chrome["both"]["status"].as_str(), Some("400 loaded,700 loaded"), "the recording");
        let (asked, failed) = last_page(live, routes, &["/both.html"]);
        let mut files: Vec<&str> = asked.split(' ').collect();
        files.sort_unstable();
        assert_eq!((files.join(" ").as_str(), failed), (SHARED_SOURCE_ASKED_PER_RULE, 0), "live {live}: asked in the order [{asked}]");
    }
}

/// A source is told from a `data:` URL by its text, which need not be ASCII: a key is made for a name in any
/// script, and a relative one is joined to its document like any other.
#[test]
fn a_key_is_made_for_a_source_whose_name_is_not_ascii() {
    let site = rustkit_layout::TopLevelSite::from_host("a.test");
    let base = Url::parse("http://a.test/dir/page.html").unwrap();
    let key = |src: &str| {
        let css = format!("@font-face {{ font-family: T; src: url(\"{src}\"); }}");
        let rule = Stylesheet::parse(&css).expect("a sheet").font_face_rules().remove(0);
        Engine::font_key(&site, Some(&base), &rule)
    };
    // Two-byte letters, so that the fifth byte is inside one.
    assert_eq!(key("\u{e9}\u{e9}\u{e9}.ttf").src, "http://a.test/dir/%C3%A9%C3%A9%C3%A9.ttf");
    assert_eq!(key("\u{65e5}\u{672c}.woff2").src, "http://a.test/dir/%E6%97%A5%E6%9C%AC.woff2");
    assert_eq!(key("\u{e9}").src, "http://a.test/dir/%C3%A9");
    assert_eq!(key("DATA:font/ttf;base64,AAAA").src, "DATA:font/ttf;base64,AAAA");
    assert_eq!(key("data").src, "http://a.test/dir/data");
}
