//! A web font's file is fetched when text uses it, whenever its rule arrived.
//!
//! The load used to fetch the file of every face its sheets declared (YouTube: 135), and none of a
//! rule that came after it.

use super::*;
use crate::script_net_tests::{serve_byte_routes, Server};

const AHEM: &[u8] = include_bytes!("../../../rustkit-text/tests/fixtures/Ahem.ttf");

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

fn loaded(page: &str, sheet: &str) -> (Engine, EngineViewId, Server) {
    let ahem = |path| (path, "font/ttf", AHEM.to_vec());
    let server = serve_byte_routes(vec![
        ahem("/used.ttf"),
        ahem("/unused.ttf"),
        ahem("/digits.ttf"),
        ahem("/letters.ttf"),
        ahem("/bold.ttf"),
        ahem("/late.ttf"),
        ("/a.css", "text/css", sheet.as_bytes().to_vec()),
        ("/", "text/html", page.as_bytes().to_vec()),
    ]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    rt().block_on(engine.load_url(view, url)).expect("load");
    (engine, view, server)
}

fn fonts_asked(server: &Server) -> Vec<String> {
    let mut paths: Vec<_> =
        server.requests.lock().unwrap().iter().map(|r| r.path.clone()).filter(|p| p.ends_with(".ttf")).collect();
    paths.sort();
    paths
}

fn width(engine: &mut Engine, view: EngineViewId) -> String {
    engine.execute_script(view, "document.getElementById('t').offsetWidth").expect("script")
}

/// Live turns until `done`, or five seconds.
fn pump_until(engine: &mut Engine, view: EngineViewId, mut done: impl FnMut(&mut Engine) -> bool) -> bool {
    let (rt, start) = (rt(), std::time::Instant::now());
    while start.elapsed() < std::time::Duration::from_secs(5) {
        rt.block_on(engine.pump_live(view, start.elapsed().as_millis() as u64));
        if done(engine) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    false
}

const FACES: &str = "@font-face { font-family: Used; src: url(/used.ttf) }
    @font-face { font-family: Unused; src: url(/unused.ttf) }
    @font-face { font-family: Parts; src: url(/digits.ttf); unicode-range: U+30-39 }
    @font-face { font-family: Parts; src: url(/letters.ttf); unicode-range: U+41-5A }
    @font-face { font-family: Used; font-weight: 700; src: url(/bold.ttf) }";

#[test]
fn the_load_fetches_only_the_files_its_text_uses() {
    let body = "<body style='font: 20px/20px Used'><span id=t>xxxx</span><p style='font-family: Parts'>12</p></body>";
    for (page, sheet) in [
        (format!("<!doctype html><html><head><link rel=stylesheet href=/a.css></head>{body}</html>"), FACES),
        (format!("<!doctype html><html><head><style>{FACES}</style></head>{body}</html>"), ""),
    ] {
        let (mut engine, view, server) = loaded(&page, sheet);
        assert_eq!(fonts_asked(&server), ["/digits.ttf", "/used.ttf"], "{page}");
        assert_eq!(width(&mut engine, view), "Number(80.0)", "laid out in the face at the end of the load");
    }
}

#[test]
fn a_face_declared_after_the_load_is_fetched_when_text_uses_it() {
    let page = "<!doctype html><html><head></head><body style='font: 20px/20px Late, monospace'><span id=t>xxxx</span></body></html>";
    let (mut engine, view, server) = loaded(page, "");
    assert_eq!(fonts_asked(&server), [""; 0]);
    assert_ne!(width(&mut engine, view), "Number(80.0)", "the fallback face is not Ahem-wide");
    engine
        .execute_script(
            view,
            "var s = document.createElement('style');
             s.textContent = '@font-face { font-family: Late; src: url(/late.ttf) } @font-face { font-family: Other; src: url(/unused.ttf) }';
             document.head.appendChild(s);",
        )
        .expect("insert");
    assert!(pump_until(&mut engine, view, |e| width(e, view) == "Number(80.0)"), "the text took the late face");
    assert_eq!(fonts_asked(&server), ["/late.ttf"], "asked for once, and only the one in use");
}

#[test]
fn text_that_appears_after_the_load_brings_its_declared_face() {
    let page = format!(
        "<!doctype html><html><head><style>{FACES}</style></head><body><span id=t style='font: 20px/20px Used'></span></body></html>"
    );
    let (mut engine, view, server) = loaded(&page, "");
    assert_eq!(fonts_asked(&server), [""; 0], "no text uses a face yet");
    engine.execute_script(view, "document.getElementById('t').textContent = 'xxxx'").expect("write");
    assert!(pump_until(&mut engine, view, |e| width(e, view) == "Number(80.0)"));
    assert_eq!(fonts_asked(&server), ["/used.ttf"]);
}
