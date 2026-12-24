//! The decoded images and the web fonts are divided by the top-level page's site, as the network cache is.

#![cfg(feature = "headless")]

use super::*;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

const PNG: &[u8] = include_bytes!("../../../../docs/diagnostics/2026-11-16/frame_canvas_shape.png");
const SVG: &[u8] = include_bytes!("../../../../docs/diagnostics/2026-11-16/frame_canvas_shape.svg");

type Route = (&'static str, &'static str, &'static [u8]);

/// Serves `routes` (path, type, body) on loopback; returns the port and what was asked for. As a stand-in replay
/// proxy it answers by the request's `x-original-url`.
fn serve(routes: &'static [Route]) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked_for = Arc::new(Mutex::new(Vec::new()));
    let log = asked_for.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]).to_string();
            let original = head.lines().filter_map(|l| l.split_once(':')).find(|(n, _)| n.eq_ignore_ascii_case("x-original-url"));
            let path = || head.split_whitespace().nth(1).unwrap_or("/").to_string();
            let asked = original.map_or_else(path, |(_, url)| url.trim().to_string());
            log.lock().unwrap().push(asked.clone());
            let found = routes.iter().find(|(path, ..)| *path == asked);
            let (status, kind, body) = found.map_or((404, "text/plain", &b""[..]), |(_, kind, body)| (200, *kind, *body));
            let head = format!("HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body);
        }
    });
    (port, asked_for)
}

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
    let (port, _) = serve(&[
        ("/one", "text/html", b"<img src=/a.png><img src=/a.svg>"),
        ("/two", "text/html", b"<p>two</p>"),
        ("/framed", "text/html", b"<iframe src=/one></iframe>"),
        ("/a.png", "image/png", PNG),
        ("/a.svg", "image/svg+xml", SVG),
    ]);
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
    // (A `localhost` page may not ask the other origin for the image at all, so nothing but a store shared by
    // the two could hold it here; the next test has two sites that may both load one image.)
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
    // And so is what its scripts load.
    let policy = engine.views[&frames[0]].script_policy.clone().expect("the frame's policy");
    assert_eq!(policy.cache_site(), Some("http://127.0.0.1"));
    assert_eq!(engine.cache_site(frames[0]).as_deref(), policy.cache_site());

    // A frame of another site would not share its page's images.
    let page = engine.images_of(view);
    let of = |site: &str| page.for_frame(&engine.lctx.image_manager, &Some(site.to_string()));
    assert!(Rc::ptr_eq(&page, &of("http://127.0.0.1")));
    assert!(!of("http://127.0.0.1 cross-site frame").holds(&images[0]));
}

/// Two sites that show one image each load it, once: the second page of a site has it from the site's store.
#[test]
fn each_site_loads_an_image_for_itself_and_then_keeps_it() {
    const IMAGE: &str = "https://img.test/a.png";
    const HTML: &[u8] = b"<img src=https://img.test/a.png onload='window.got = this.naturalWidth'>";
    let (port, asked_for) = serve(&[
        ("https://a.test/one", "text/html", HTML),
        ("https://b.test/one", "text/html", HTML),
        ("https://b.test/two", "text/html", HTML),
        (IMAGE, "image/png", PNG),
    ]);
    let proxy = Url::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    let config = EngineConfig { replay_proxy: Some(proxy), post_load_requests_live: true, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    let image = Url::parse(IMAGE).unwrap();
    // The page, and how often the image has been asked for once it is loaded.
    for (page, requests) in
        [("https://a.test/one", 1), ("https://b.test/one", 2), ("https://b.test/two", 2), ("https://a.test/one", 3)]
    {
        load(&mut engine, view, page);
        assert!(engine.images_of(view).holds(&image), "{page} has the image");
        let got = engine.execute_script(view, "String(window.got)").unwrap();
        assert_eq!(got, "String(\"100\")", "{page} hears its load");
        assert_eq!(asked_for.lock().unwrap().iter().filter(|url| *url == IMAGE).count(), requests, "{page}");
    }
}

/// An https page loads its http images over https, one that an http page of the same host has loaded included.
#[test]
fn an_https_page_loads_an_http_pages_image_for_itself() {
    const IMAGE: &str = "http://a.test/a.png";
    const HTML: &[u8] = b"<img src=http://a.test/a.png onload='window.got = 1' onerror='window.got = 0'>";
    let (port, asked_for) = serve(&[
        ("http://a.test/one", "text/html", HTML),
        ("https://a.test/two", "text/html", HTML),
        // Not there over https.
        (IMAGE, "image/png", PNG),
    ]);
    let proxy = Url::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    let config = EngineConfig { replay_proxy: Some(proxy), post_load_requests_live: true, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    let image = Url::parse(IMAGE).unwrap();
    for (page, shown) in [("http://a.test/one", true), ("https://a.test/two", false)] {
        load(&mut engine, view, page);
        assert_eq!(engine.images_of(view).holds(&image), shown, "{page}");
        let got = engine.execute_script(view, "String(window.got)").unwrap();
        assert_eq!(got, format!("String(\"{}\")", u8::from(shown)), "{page}");
    }
    let asked_for = asked_for.lock().unwrap();
    assert_eq!(asked_for.iter().filter(|url| *url == IMAGE).count(), 1, "{asked_for:?}");
    assert!(asked_for.iter().any(|url| url == "https://a.test/a.png"), "{asked_for:?}");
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
