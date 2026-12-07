//! An inline-block's baseline is its last line box, but not one inside a
//! scroll container: Chrome 148 gives an inline-block whose last in-flow
//! child is an `overflow: hidden` block its bottom margin edge as the
//! baseline, lines or not (`overflow: clip` is not a scroll container and
//! keeps them). In an inline flex container the search goes on to the
//! other items. The engine sat the box on the hidden lines: netflix's FAQ
//! (an inline-flex whose items hold `max-height: 0; overflow: hidden`
//! answers) grew its line by 46px. Each `#id` is a block holding "x" and
//! the atomic inline; boxes (`id:top:height`) from Chrome for Testing
//! 148.0.7778.216, 800 x 600.

use super::*;
use crate::script_net_tests::serve_routes;

const PAGE: &str = r#"<!doctype html><body style='margin:0'><div id=a>x<div style='display:inline-block;width:300px'><div style='overflow:hidden;max-height:0'>a<br>b<br>c</div></div></div><div id=b>x<div style='display:inline-block;width:300px'><div style='overflow:hidden'>a<br>b<br>c</div></div></div><div id=c>x<div style='display:inline-block;width:300px'><div style='overflow:hidden;height:20px'>a<br>b<br>c</div></div></div><div id=d>x<div style='display:inline-block;width:300px'><div>first</div><div style='overflow:hidden'>a<br>b<br>c</div></div></div><div id=e>x<div style='display:inline-flex;flex-direction:column;width:300px'><div>first</div><div style='overflow:hidden'>a<br>b<br>c</div></div></div><div id=g>x<div style='display:inline-block;width:300px'><div style='overflow:clip;max-height:0'>a<br>b<br>c</div></div></div><div id=h>x<div style='display:inline-block;width:300px'><div style='overflow:hidden;max-height:0'>a<br>b<br>c</div><div>last</div></div></div></body>"#;

#[test]
fn an_inline_blocks_baseline_skips_lines_inside_a_scroll_container() {
    let server = serve_routes(vec![("/", "text/html", PAGE.to_string())]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    let value = engine
        .execute_script(
            view,
            "String(['a','b','c','d','e','g','h'].map(function (i) { var r = document.getElementById(i).getBoundingClientRect(); \
             return i + ':' + r.top + ':' + r.height; }).join(' '))",
        )
        .unwrap();
    let got = value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value);
    assert_eq!(got, "a:0:18 b:18:58 c:76:24 d:100:76 e:176:72 g:248:54 h:302:18");
}
