//! The decoded images and the web fonts are divided by the top-level page's site, as the network cache is.

#![cfg(all(target_os = "macos", feature = "headless"))]

use super::*;
use crate::canvas_context_tests::serve_with_redirects;

const PNG: &[u8] = include_bytes!("../../../../docs/diagnostics/2026-11-16/frame_canvas_shape.png");
const SVG: &[u8] = include_bytes!("../../../../docs/diagnostics/2026-11-16/frame_canvas_shape.svg");

fn load(engine: &mut Engine, view: EngineViewId, url: &str) {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        engine.load_url(view, Url::parse(url).unwrap()).await.expect("load_url");
        engine.load_subresources(view).await.expect("subresources");
        for _ in 0..20 {
            engine.pump_live(view, 5).await;
        }
    });
}

#[test]
fn a_page_keeps_the_images_of_its_own_site_only() {
    let html = |body: &str| body.as_bytes().to_vec();
    let port = serve_with_redirects(|_| {
        vec![
            ("/one".into(), 200, String::new(), "text/html", html("<img src=/a.png><img src=/a.svg>")),
            ("/two".into(), 200, String::new(), "text/html", html("<p>two</p>")),
            ("/framed".into(), 200, String::new(), "text/html", html("<iframe src=/one></iframe>")),
            ("/a.png".into(), 200, String::new(), "image/png", PNG.to_vec()),
            ("/a.svg".into(), 200, String::new(), "image/svg+xml", SVG.to_vec()),
        ]
    });
    let config = EngineConfig { nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let bounds = Bounds { x: 0, y: 0, width: 400, height: 300 };
    let view = engine.create_headless_view(bounds).expect("view");
    let at = |host: &str, path: &str| format!("http://{host}:{port}{path}");
    let images = ["/a.png", "/a.svg"].map(|path| Url::parse(&at("127.0.0.1", path)).unwrap());

    load(&mut engine, view, &at("127.0.0.1", "/one"));
    let first = engine.images_of(view);
    assert!(images.iter().all(|url| first.holds(url)), "the page's images are in its store");

    // The next page of the site finds them; one of another site has a store of its own, and so has the first
    // site's page after that one.
    load(&mut engine, view, &at("127.0.0.1", "/two"));
    assert!(Rc::ptr_eq(&first, &engine.images_of(view)));
    load(&mut engine, view, &at("localhost", "/two"));
    let other = engine.images_of(view);
    assert!(images.iter().all(|url| !other.holds(url)));
    load(&mut engine, view, &at("127.0.0.1", "/two"));
    assert!(images.iter().all(|url| !engine.images_of(view).holds(url)));

    // So has a second view, whatever its site.
    let second = engine.create_headless_view(bounds).expect("view");
    load(&mut engine, second, &at("127.0.0.1", "/two"));
    assert!(!Rc::ptr_eq(&engine.images_of(view), &engine.images_of(second)));

    // A frame's images are its page's.
    load(&mut engine, view, &at("127.0.0.1", "/framed"));
    let frames: Vec<_> = engine.views[&view].frames.values().map(|frame| frame.view).collect();
    assert_eq!(frames.len(), 1, "the frame loaded");
    assert!(Rc::ptr_eq(&engine.images_of(view), &engine.images_of(frames[0])));
    assert!(images.iter().all(|url| engine.images_of(view).holds(url)));
    assert_eq!(engine.font_site(view), engine.font_site(frames[0]));
}

/// A page with no site (`about:blank`, a file) shares its images with no other.
#[test]
fn a_page_of_no_site_starts_empty() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    engine.load_html(view, "<p>one</p>").expect("load");
    let first = engine.images_of(view);
    engine.load_html(view, "<p>two</p>").expect("load");
    assert!(!Rc::ptr_eq(&first, &engine.images_of(view)));
}

/// A font partition is the page's site: its scheme counts, its subdomains do not.
#[test]
fn a_font_partition_is_the_schemeful_site() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    let mut site = |url: &str| {
        engine.views.get_mut(&view).unwrap().url = Some(Url::parse(url).unwrap());
        engine.font_site(view)
    };
    assert_eq!(site("https://a.example.com/"), site("https://b.example.com/"));
    assert_ne!(site("https://a.example.com/"), site("http://a.example.com/"));
    assert_eq!(site("file:///tmp/x.html"), rustkit_layout::TopLevelSite::opaque());
}
