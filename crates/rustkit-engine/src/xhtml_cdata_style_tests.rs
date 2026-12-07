//! XHTML-CDATA-STYLE: a document served as `application/xhtml+xml` reads
//! its `<style>` and `<script>` text as XML does. A CDATA section is its
//! contents, a comment is nothing, and `&gt;` is `>`. Pixels and DOM reads
//! from Chrome for Testing 148.0.7778.216 at 800 x 600, the pages served
//! over HTTP with each content type.
//!
//! Until 2026-12-07 the HTML raw-text rules applied: the markers stayed in
//! the stylesheet, `<![CDATA[ div { ... } ]]>` was one invalid rule, and
//! WPT's `css/reference/ref-filled-green-100px-square.xht` (every CSS2.1
//! reftest's reference) showed no square.

use super::*;
use crate::error_page_script_tests::{serve, text};

/// One page per case: a CDATA-wrapped sheet (#a green), a commented-out
/// rule in a sheet (#b not red), an entity in a selector (#c blue), a
/// CDATA-wrapped script that uses `<` and `&&` (#d lime), an entity in a
/// script (#e purple), and a script line inside a comment (no title).
const PAGE: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.0 Strict//EN" "http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd">
<html xmlns="http://www.w3.org/1999/xhtml">
<head>
<style type="text/css"><![CDATA[
body { margin: 0 }
#a { background-color: green; height: 100px; width: 100px; }
]]></style>
<style type="text/css">
<!-- #b { background-color: red; } -->
#b { height: 100px; width: 100px; position: absolute; left: 120px; top: 0; }
#c &gt; i { display: block; background-color: blue; height: 100px; width: 100px; }
#c { position: absolute; left: 240px; top: 0; }
</style>
<script type="text/javascript"><![CDATA[
function go() { if (1 < 2 && document.getElementById('d')) document.getElementById('d').style.backgroundColor = 'lime'; }
]]></script>
<script type="text/javascript">
<!-- document.title = 'commented'; -->
function go2() { if (2 &gt; 1) document.getElementById('e').style.backgroundColor = 'purple'; }
</script>
</head>
<body onload="go(); go2()">
<div id="a"></div>
<div id="b"></div>
<div id="c"><i></i></div>
<div id="d" style="position:absolute;left:360px;top:0;width:100px;height:100px"></div>
<div id="e" style="position:absolute;left:480px;top:0;width:100px;height:100px"></div>
</body>
</html>
"##;

/// WPT `css/reference/ref-filled-green-100px-square.xht`, as published.
const WPT_REF: &str = r##"<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.0 Strict//EN" "http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd">
<html xmlns="http://www.w3.org/1999/xhtml">
 <head>
  <title>CSS Reftest Reference</title>
  <link rel="author" title="Gérard Talbot" href="http://www.gtalbot.org/BrowserBugsSection/css21testsuite/" />
  <style type="text/css"><![CDATA[
  div
  {
  background-color: green;
  height: 100px;
  width: 100px;
  }
  ]]></style>
 </head>
 <body>
  <p>Test passes if there is a filled green square and <strong>no red</strong>.</p>
  <div></div>
 </body>
</html>
"##;

fn pages(path: &str, _cookie: &str) -> (u16, &'static str, Vec<(&'static str, &'static str)>, String) {
    match path {
        "/t1.xht" => (200, "application/xhtml+xml", vec![], PAGE.into()),
        "/ref.xht" => (200, "application/xhtml+xml", vec![], WPT_REF.into()),
        // The same reference served as HTML is unstyled in Chrome too.
        "/ref.html" => (200, "text/html", vec![], WPT_REF.into()),
        _ => (404, "text/plain", vec![], String::new()),
    }
}

fn pixels(path: &str, points: &[(u32, u32)]) -> (String, Engine, EngineViewId) {
    let server = serve(pages);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, server.url(path))).expect("load");
    let (w, _h, rgba) = engine.frame_rgba(view).expect("frame");
    let got = points
        .iter()
        .map(|&(x, y)| {
            let i = ((y * w + x) * 4) as usize;
            format!("{x},{y}:{},{},{}", rgba[i], rgba[i + 1], rgba[i + 2])
        })
        .collect::<Vec<_>>()
        .join(" ");
    (got, engine, view)
}

#[test]
fn an_xhtml_page_reads_cdata_and_comments_in_style_and_script_as_xml() {
    let (got, mut engine, view) = pixels("/t1.xht", &[(50, 50), (170, 50), (290, 50), (410, 50), (530, 50)]);
    assert_eq!(got, "50,50:0,128,0 170,50:255,255,255 290,50:0,0,255 410,50:0,255,0 530,50:128,0,128");
    // No title (the script line inside a comment did not run), and the
    // sheet's text is the section's, without the markers (Chrome).
    assert_eq!(
        text(&mut engine, view, "document.title + '|' + JSON.stringify(document.querySelector('style').textContent)"),
        r#"String("|\"\\nbody { margin: 0 }\\n#a { background-color: green; height: 100px; width: 100px; }\\n\"")"#
    );
}

#[test]
fn the_wpt_green_square_reference_has_its_square() {
    let (got, ..) = pixels("/ref.xht", &[(50, 100), (8, 50), (107, 149), (108, 150), (7, 100)]);
    assert_eq!(got, "50,100:0,128,0 8,50:0,128,0 107,149:0,128,0 108,150:255,255,255 7,100:255,255,255");
    let (got, ..) = pixels("/ref.html", &[(50, 100)]);
    assert_eq!(got, "50,100:255,255,255");
}

/// Not XHTML-specific, found on the way: the whitespace between `<head>`
/// and a `<style>`, `<script>`, `<title>` or `<meta>` stayed in the tree
/// builder's buffer and went into the next element that took text, so the
/// sheet's text was "\nx". Chrome 148 keeps it as the head's own text.
#[test]
fn whitespace_before_a_head_child_is_the_heads() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    engine
        .load_html(
            view,
            "<html><head>\n<meta charset=\"utf-8\">\n<style>x</style>\n<title>t</title>\n<script>1</script></head><body></body></html>",
        )
        .unwrap();
    assert_eq!(
        text(
            &mut engine,
            view,
            "JSON.stringify([document.querySelector('style').textContent, document.querySelector('script').text, document.querySelector('title').textContent, Array.from(document.head.childNodes).map(n => n.nodeName).join(',')])"
        ),
        r##"String("[\"x\",\"1\",\"t\",\"#text,META,#text,STYLE,#text,TITLE,#text,SCRIPT\"]")"##
    );
}
