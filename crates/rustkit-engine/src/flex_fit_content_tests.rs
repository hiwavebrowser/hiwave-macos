//! `width: fit-content` / `max-content` / `min-content` on a flex item whose
//! cross axis is the width (a column container), and `height: fit-content`
//! on a row item. netflix's FAQ heading box is `display: flex; width:
//! fit-content` in a column: RustKit made it 0 wide (`Length::FitContent`
//! read as 0px), so "Frequently Asked Questions" broke one word per line and
//! the section was a narrow column (Pete's hand test 12-06). `max-content`
//! stretched to the container instead. A row item's `height: fit-content`
//! was 0 tall.
//!
//! These sizes are the item's own intrinsic sizes (css-sizing-3 §3.2) and
//! not `auto`, so the item does not stretch.
//!
//! Expected rows from the pinned Chrome for Testing 148.0.7778.216.

use super::*;

const BOXES: &str = "Array.prototype.map.call(document.querySelectorAll('[id]'), function (e) {\
    var r = e.getBoundingClientRect();\
    return e.id + ':' + Math.round(r.left) + ':' + Math.round(r.top) + ':' + Math.round(r.width) + ':' + Math.round(r.height);\
    }).join(' ')";

const H2: &str = "<h2 style='margin:0'>Frequently Asked Questions</h2>";

#[test]
#[cfg(all(target_os = "macos", feature = "headless"))]
fn intrinsic_size_keywords_on_flex_items_are_as_in_chrome() {
    let html = format!(
        "<!doctype html><body style='margin:0'>\
         <div style='display:inline-flex;flex-direction:column;width:984px'>\
         <div id=a style='display:flex;flex-wrap:wrap;width:fit-content'>{H2}</div>\
         <div id=b style='--w:fit-content;display:flex;width:var(--w,inherit)'>{H2}</div>\
         <div id=c style='width:fit-content'>{H2}</div></div>\
         <div style='display:flex;flex-direction:column;width:984px'>\
         <div id=f style='display:flex;width:fit-content'>{H2}</div>\
         <div id=g style='display:flex;width:max-content'>{H2}</div>\
         <div id=h style='width:min-content'>{H2}</div>\
         <div id=i style='width:fit-content;padding:0 10px;margin:0 5px'>{H2}</div></div>\
         <div style='display:flex;flex-direction:column;width:100px'>\
         <div id=j style='width:fit-content'>{H2}</div></div>\
         <div style='display:flex;height:100px'><div id=k style='height:fit-content'>\
         <h2 style='margin:0'>FAQ</h2></div></div>"
    );
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine
        .create_headless_view(Bounds::new(0, 0, 1280, 800))
        .expect("headless view");
    engine.load_html(id, &html).expect("load_html");
    let value = engine.execute_script(id, BOXES).expect("script");
    let got = value
        .strip_prefix("String(\"")
        .and_then(|v| v.strip_suffix("\")"))
        .unwrap_or(&value);
    assert_eq!(
        got,
        "a:0:0:289:28 b:0:28:289:28 c:0:56:289:28 f:0:84:289:28 g:0:112:289:28 \
         h:0:140:113:84 i:5:224:309:28 j:0:252:113:84 k:0:336:49:28"
    );
}
