//! The baseline a flex or grid container gives the line it sits on, and the
//! one it gives an inline-block's last-line search: its FIRST baseline.
//!
//! css-flexbox-1 §8.5 and css-grid-2 §11.8 (as Chrome 148 does it): the
//! baseline is the first item's (the startmost item on the first line, so
//! the last in DOM order for `row-reverse`; `order` counts), and an item's
//! baseline is its own first line, looked for from the top, inside scroll
//! containers too (clamped to that container's box). An item without a line
//! synthesizes one from its border-box bottom. A container with no items has
//! none, and an inline-block's search goes on to earlier content.
//!
//! RustKit searched every box from the end: a flex container sat on its LAST
//! item's LAST line. netflix's FAQ items (a heading, then a collapsed answer)
//! put the line under the FAQ 4-46 px low. The grid case (`w`) is the
//! #1801 R2 nit.
//!
//! Each case is a 600 px block holding a `x` span and the box; the row is
//! `id:x-top-minus-box-top:box-height`, so the first number is where the
//! box's baseline sits (the span's ascent above it). Expected rows from the
//! pinned Chrome for Testing 148.0.7778.216.

use super::*;

const ROWS: &str = "Array.prototype.filter.call(document.querySelectorAll('div[id]'), function (e) { return e.id.length == 2; })\
    .map(function (e) {\
    var x = document.getElementById(e.id[0] + 'x').getBoundingClientRect(), r = e.getBoundingClientRect();\
    return e.id[0] + ':' + Math.round(x.top - r.top) + ':' + Math.round(r.height);\
    }).join(' ')";

#[test]
#[cfg(all(target_os = "macos", feature = "headless"))]
fn a_flex_or_grid_container_sits_on_its_first_items_first_line() {
    let html = concat!(
         "<!doctype html><body style='margin:0;font:16px/18px Helvetica'>",
         "<div id=a style='width:600px'><span id=ax>x</span><div id=ai style='display:inline-flex'><div>a</div><div>b<br>c<br>d</div></div></div>",
         "<div id=b style='width:600px'><span id=bx>x</span><div id=bi style='display:inline-flex'><div style='padding-top:20px'>a</div><div>b<br>c</div></div></div>",
         "<div id=c style='width:600px'><span id=cx>x</span><div id=ci style='display:inline-flex;flex-direction:column'><div>a<br>b<br>c</div><div>z</div></div></div>",
         "<div id=d style='width:600px'><span id=dx>x</span><div id=di style='display:inline-flex;flex-direction:column'><div>a<br>b<br>c</div><div style='order:-1;padding-top:10px'>z</div></div></div>",
         "<div id=e style='width:600px'><span id=ex>x</span><div id=ei style='display:inline-flex'><div style='width:20px;height:30px'></div><div>b<br>c</div></div></div>",
         "<div id=f style='width:600px'><span id=fx>x</span><div id=fi style='display:inline-flex;flex-direction:column'><div><h3 style='margin:0;height:40px'>Q</h3><div style='overflow:hidden;max-height:0'>a<br>b<br>c</div></div></div></div>",
         "<div id=g style='width:600px'><span id=gx>x</span><div id=gi style='display:inline-flex;flex-direction:row-reverse'><div>a</div><div style='padding-top:10px'>b</div></div></div>",
         "<div id=h style='width:600px'><span id=hx>x</span><div id=hi style='display:inline-grid'><div>a<br>b</div></div></div>",
         "<div id=i style='width:600px'><span id=ix>x</span><div id=ii style='display:inline-flex'><div style='display:inline-block'>a<br>b</div></div></div>",
         "<div id=j style='width:600px'><span id=jx>x</span><div id=ji style='display:inline-block'><div style='display:flex'><div>a<br>b</div><div>c<br>d<br>e</div></div></div></div>",
         "<div id=k style='width:600px'><span id=kx>x</span><div id=ki style='display:inline-block'><div style='display:flex;flex-direction:column'><div>a<br>b</div><div>c</div></div></div></div>",
         "<div id=l style='width:600px'><span id=lx>x</span><div id=li style='display:inline-flex;flex-direction:column'><div><div style='overflow:hidden;height:20px'>a<br>b</div><div>z</div></div></div></div>",
         "<div id=m style='width:600px'><span id=mx>x</span><div id=mi style='display:inline-flex'><div style='overflow:hidden;height:30px'>a<br>b<br>c</div></div></div>",
         "<div id=n style='width:600px'><span id=nx>x</span><div id=ni style='display:inline-flex;flex-wrap:wrap;width:40px'><div style='width:30px'>a</div><div style='width:30px'>b<br>c</div></div></div>",
         "<div id=o style='width:600px'><span id=ox>x</span><div id=oi style='display:inline-flex;align-items:baseline'><div style='padding-top:20px'>a</div><div style='padding-top:5px;line-height:30px'>b</div></div></div>",
         "<div id=p style='width:600px'><span id=px>x</span><div id=pi style='display:inline-grid;grid-template-columns:20px 20px'><div style='padding-top:15px'>a</div><div>b<br>c</div></div></div>",
         "<div id=q style='width:600px'><span id=qx>x</span><div id=qi style='display:inline-block'><div>a</div><div style='display:flex;flex-direction:column'><div>b</div><div>c<br>d</div></div></div></div>",
         "<div id=r style='width:600px'><span id=rx>x</span><div id=ri style='display:inline-block;width:300px'><div>first</div><div style='overflow:hidden;height:20px;display:flex'>a</div></div></div>",
         "<div id=s style='width:600px'><span id=sx>x</span><div id=si style='display:inline-block;width:300px'><div>first</div><div style='overflow:hidden;height:40px;display:flex;padding-top:10px'>a</div></div></div>",
         "<div id=t style='width:600px'><span id=tx>x</span><div id=ti style='display:inline-block;width:300px'><div>first</div><div style='height:40px;display:flex;padding-top:10px'>a</div></div></div>",
         "<div id=u style='width:600px'><span id=ux>x</span><div id=ui style='display:inline-block;width:300px'><div>first</div><div style='display:flex'></div></div></div>",
         "<div id=v style='width:600px'><span id=vx>x</span><div id=vi style='display:inline-block;width:300px'><div>first</div><div style='display:flex'><div style='height:10px;width:10px'></div></div></div></div>",
         "<div id=w style='width:600px'><span id=wx>x</span><div id=wi style='display:inline-grid'><div><div style='overflow:hidden;height:20px'>a<br>b</div></div></div></div>",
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
        "a:0:54 b:20:38 c:0:72 d:10:82 e:16:36 f:1:40 g:10:28 h:0:36 \
         i:0:36 j:0:54 k:0:54 l:0:38 m:0:30 n:0:54 o:20:44 p:15:36 \
         q:18:72 r:18:38 s:28:68 t:28:68 u:0:18 v:14:28 w:0:20"
    );
}
