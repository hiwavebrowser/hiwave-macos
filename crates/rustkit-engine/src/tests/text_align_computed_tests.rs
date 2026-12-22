//! `text-align` computes to the keyword it was given: `start` is its initial
//! value, not `left` (Chromium 148 reads `start` on an element nothing aligned,
//! `css_wide_cases.json`), and `getComputedStyle` reports `direction`.

use super::*;

fn read(html: &str, property: &str) -> String {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    engine.load_html(view, html).expect("load");
    engine
        .execute_script(view, &format!("getComputedStyle(document.getElementById('t')).{property}"))
        .expect("script")
}

#[test]
fn text_align_reads_back_as_written() {
    for (css, want) in [
        ("", "start"),
        ("text-align:start", "start"),
        ("text-align:end", "end"),
        ("text-align:left", "left"),
        ("text-align:RIGHT", "right"),
        ("text-align:justify", "justify"),
        ("text-align:center;text-align:junk", "center"),
        ("text-align:initial", "start"),
    ] {
        let got = read(&format!("<!doctype html><p id=t style='{css}'>x</p>"), "textAlign");
        assert_eq!(got, format!("String({want:?})"), "{css}");
    }
    assert_eq!(read("<!doctype html><div style='text-align:end'><p id=t>x</p></div>", "textAlign"), "String(\"end\")");
}

#[test]
fn direction_is_reported() {
    for (html, want) in [
        ("<p id=t>x</p>", "ltr"),
        ("<p id=t style='direction:rtl'>x</p>", "rtl"),
        ("<p id=t dir=rtl>x</p>", "rtl"),
        ("<div dir=rtl><p id=t>x</p></div>", "rtl"),
        ("<div dir=rtl><p id=t dir=ltr>x</p></div>", "ltr"),
    ] {
        assert_eq!(read(&format!("<!doctype html>{html}"), "direction"), format!("String({want:?})"), "{html}");
    }
}

/// `start` lines sit left and `end` lines right.
#[test]
fn start_and_end_align_as_left_and_right() {
    let x = |css: &str| {
        let html = format!("<!doctype html><style>body{{margin:0}}p{{width:300px;{css}}}</style><p><b id=t style='display:inline-block;width:40px'></b></p>");
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
        engine.load_html(view, &html).expect("load");
        engine.execute_script(view, "document.getElementById('t').getBoundingClientRect().x").expect("script")
    };
    assert_eq!(x("text-align:start"), x("text-align:left"));
    assert_eq!(x("text-align:end"), x("text-align:right"));
    assert_ne!(x("text-align:end"), x("text-align:start"));
}
