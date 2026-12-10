//! `align-items: baseline` and `align-self: baseline` in a flex line.
//!
//! css-flexbox-1 §8.3 and §9.4 step 8: the baseline-aligned items of a line
//! share a baseline, each item's first baseline (its first line, or its
//! border-box bottom when it has none, which FLEX-FIRST-BASELINE's
//! `container_first_baseline` / `first_line_baseline` give). The item whose
//! baseline is farthest from its cross-start margin edge sits at the line's
//! cross start; the others move down to its baseline. The line's cross size
//! is the largest distance above the baseline plus the largest below it,
//! when that exceeds the tallest item.
//!
//! RustKit treated `baseline` as `flex-start`: every item sat at the line's
//! top (`a`: a 20px padding-top item beside a 30px-line one gave a 38 tall
//! container for Chrome's 44). In a column container baseline alignment
//! falls back to `flex-start` (`g`).
//!
//! Rows: each container's height, then each item's top relative to its
//! container and its height. Expected rows from the pinned Chrome for
//! Testing 148.0.7778.216.

use super::*;

const ROWS: &str = "(()=>{const o=[];document.querySelectorAll('body > div').forEach(c=>{const cr=c.getBoundingClientRect();o.push(c.id+':'+Math.round(cr.height));c.querySelectorAll('[id]').forEach(e=>{const r=e.getBoundingClientRect();o.push(e.id+':'+Math.round(r.top-cr.top)+':'+Math.round(r.height))})});return o.join(' ')})()";

#[test]
#[cfg(all(target_os = "macos", feature = "headless"))]
fn baseline_aligned_flex_items_share_their_first_baseline() {
    let html = concat!(
        "<!doctype html><body style='margin:0;font:16px Helvetica'>",
        "<div id=a style='display:flex;align-items:baseline;width:600px'><div id=a1 style='padding-top:20px'>a</div><div id=a2 style='padding-top:5px;line-height:30px'>b</div></div>",
        "<div id=b style='display:flex;align-items:baseline;width:600px'><div id=b1>a</div><div id=b2 style='font-size:32px'>B</div><div id=b3 style='font-size:10px'>c</div></div>",
        "<div id=c style='display:flex;width:600px'><div id=c1 style='align-self:baseline'>a</div><div id=c2 style='align-self:baseline;font-size:32px'>B</div><div id=c3>c</div></div>",
        "<div id=d style='display:flex;align-items:baseline;width:600px'><div id=d1 style='margin-top:10px'>a</div><div id=d2 style='border-top:6px solid'>b</div></div>",
        "<div id=e style='display:flex;align-items:baseline;width:600px'><div id=e1 style='width:40px;height:40px'></div><div id=e2>b</div></div>",
        "<div id=f style='display:flex;align-items:baseline;width:600px'><div id=f1>first<br>second</div><div id=f2 style='font-size:24px'>B</div></div>",
        "<div id=g style='display:flex;flex-direction:column;align-items:baseline;width:600px'><div id=g1 style='padding-top:20px'>a</div><div id=g2>b</div></div>",
        "<div id=h style='display:flex;align-items:baseline;height:100px;width:600px'><div id=h1 style='padding-top:20px'>a</div><div id=h2 style='font-size:32px'>B</div></div>",
        "<div id=i style='display:flex;flex-wrap:wrap;align-items:baseline;width:100px'><div id=i1 style='width:60px;padding-top:10px'>a</div><div id=i2 style='width:30px;font-size:24px'>B</div><div id=i3 style='width:60px'>c</div><div id=i4 style='width:30px;padding-top:8px'>d</div></div>",
        "<div id=j style='display:flex;align-items:baseline;width:600px'><div id=j1 style='padding-top:20px'>a</div><img id=j2 style='width:20px;height:30px'></div>",
        "</body>",
    );
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine
        .create_headless_view(Bounds::new(0, 0, 1280, 800))
        .expect("headless view");
    engine.load_html(id, html).expect("load_html");
    let value = engine.execute_script(id, ROWS).expect("script");
    let got = value
        .strip_prefix("String(\"")
        .and_then(|v| v.strip_suffix("\")"))
        .unwrap_or(&value);
    assert_eq!(
        got,
        "a:44 a1:0:38 a2:9:35 b:37 b1:16:18 b2:0:37 b3:20:12 c:37 c1:16:18 c2:0:37 c3:0:37 \
         d:28 d1:10:18 d2:4:24 e:44 e1:0:40 e2:26:18 f:44 f1:8:36 f2:0:28 g:56 g1:0:38 g2:38:18 \
         h:100 h1:0:38 h2:4:37 i:56 i1:0:28 i2:2:28 i3:38:18 i4:30:26 j:38 j1:0:38 j2:4:30"
    );
}
