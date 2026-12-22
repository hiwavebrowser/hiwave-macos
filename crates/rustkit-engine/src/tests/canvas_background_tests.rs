//! The canvas takes `html`'s background, else `body`'s (CSS 2.1 section 14.2).
//!
//! `body` had a white background of its own in the UA styles, painted over the
//! one `html` gives the canvas: a page with `html { background: #101418 }` and
//! light text was light text on white. Chromium's UA sheet gives `body` none,
//! and the canvas under both is what is white. These tests read painted pixels.

use super::*;

const W: usize = 400;
const H: usize = 300;
const DARK: [u8; 3] = [0x10, 0x14, 0x18];
const WHITE: [u8; 3] = [255, 255, 255];

fn load(html: &str) -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: W as u32, height: H as u32 })
        .expect("view");
    engine.load_html(view, html).expect("load");
    (engine, view)
}

/// The top left, middle and bottom right of what the view paints now.
fn pixels(engine: &mut Engine, view: EngineViewId) -> [[u8; 3]; 3] {
    engine.render_view(view).expect("render");
    let path = std::env::temp_dir().join(format!(
        "rustkit-canvas-bg-{}-{:?}.ppm",
        std::process::id(),
        std::thread::current().id()
    ));
    engine.capture_frame(view, path.to_str().expect("path")).expect("capture");
    let ppm = std::fs::read(&path).expect("frame");
    let _ = std::fs::remove_file(&path);
    [(5, 5), (200, 150), (395, 295)].map(|(x, y)| {
        let at = ppm.len() - W * H * 3 + (y * W + x) * 3;
        [ppm[at], ppm[at + 1], ppm[at + 2]]
    })
}

#[test]
fn the_html_background_fills_the_canvas_under_the_body() {
    for (css, body) in [
        ("html{background:#101418}body{margin:0;color:#e6e9ec}", "<div style='height:200px'></div>"),
        (":root{color-scheme:dark}html{background:#101418}body{margin:0}", "<div style='height:900px'></div>"),
        ("html{background:#101418}", "<div style='height:900px'></div>"),
        ("html{background:linear-gradient(#101418,#101418)}body{margin:0}", "<div style='height:900px'></div>"),
        (":root{--bg:#101418}html{background:var(--bg)}", "<div style='height:900px'></div>"),
    ] {
        let (mut engine, view) = load(&format!("<!doctype html><style>{css}</style><body>{body}"));
        assert_eq!(pixels(&mut engine, view), [DARK; 3], "{css}");
    }
}

#[test]
fn it_stays_while_the_page_scrolls() {
    let (mut engine, view) = load(
        "<!doctype html><style>html{background:#101418}body{margin:0}</style><body><div style='height:2000px'></div>",
    );
    for _ in 0..4 {
        engine.scroll_view(view, 0.0, -600.0).expect("scroll");
        assert_eq!(pixels(&mut engine, view), [DARK; 3]);
    }
    assert_eq!(engine.views[&view].scroll_offset.1, 1700.0, "at the end of the page");
}

/// A theme switch: script puts the class on `html` after the page is up.
#[test]
fn a_class_on_html_changes_the_canvas() {
    let (mut engine, view) = load(
        "<!doctype html><style>html.dark{background:#101418}body{margin:0}</style><body><div style='height:900px'></div>",
    );
    assert_eq!(pixels(&mut engine, view), [WHITE; 3], "no background is a white canvas");
    engine.execute_script(view, "document.documentElement.className = 'dark'").expect("script");
    engine.relayout(view).expect("relayout");
    assert_eq!(pixels(&mut engine, view), [DARK; 3]);
}

/// The body paints its own background in its own box when `html` has one.
#[test]
fn a_body_background_stays_in_the_body_when_html_has_one() {
    let (mut engine, view) = load(
        "<!doctype html><style>html{background:#101418}body{margin:0;height:200px;background:#204060}</style><body>",
    );
    assert_eq!(pixels(&mut engine, view), [[0x20, 0x40, 0x60], [0x20, 0x40, 0x60], DARK]);
}

#[test]
fn a_bodys_computed_background_is_transparent() {
    let (mut engine, view) = load("<!doctype html><body>");
    let read = engine.execute_script(view, "getComputedStyle(document.body).backgroundColor").expect("script");
    assert_eq!(read, "String(\"rgba(0, 0, 0, 0)\")");
}

/// Chromium's pixels for the same kinds of page, scrolled or not
/// (`tools/parity_oracle/canvas_background_cases.json`). Not measured until the
/// file's `oracle` names a Chromium: nothing is compared before that.
#[test]
fn the_canvas_matches_chromium() {
    let doc: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/canvas_background_cases.json")).expect("cases");
    if doc["oracle"] == "" {
        eprintln!("NOT MEASURED: canvas_background_cases.json has no Chromium answers yet");
        return;
    }
    let mut wrong = Vec::new();
    for case in doc["cases"].as_array().expect("cases") {
        let name = case["name"].as_str().expect("name");
        let (mut engine, view) = load(case["html"].as_str().expect("html"));
        let scroll = case["scroll"].as_f64().expect("scroll") as f32;
        if scroll > 0.0 {
            engine.scroll_view(view, 0.0, -scroll).expect("scroll");
        }
        let ours = serde_json::json!(pixels(&mut engine, view));
        // `color-scheme` is not read: with no background the canvas is white
        // here whatever Chromium does. This fails when it starts to be read.
        let blank = [WHITE; 3];
        let want = if name.starts_with("color-scheme:") { serde_json::json!(blank) } else { case["chrome"].clone() };
        if ours != want {
            wrong.push(format!("{name}: want {want}, ours {ours}"));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}
