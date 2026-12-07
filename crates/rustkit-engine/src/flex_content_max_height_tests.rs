//! A column flex item's content height ignored a descendant's
//! `max-height`: around a 3-line `max-height: 0; overflow: hidden` block
//! the item was 54px tall (the block itself correctly 0). Chrome 148: 0.
//! Netflix's FAQ answers are such blocks, collapsed until opened; the last
//! one's hidden text lengthened the FAQ list by 120px. Boxes
//! (`id:top:height`) from Chrome for Testing 148.0.7778.216, 800 x 600.

use super::*;
use crate::script_net_tests::serve_routes;

const PAGE: &str = r#"<!doctype html><body style='margin:0'><div style='display:flex;flex-direction:column;width:400px'><div id=a><div style='max-height:0;overflow:hidden'>a<br>b<br>c</div></div><div id=b><div style='max-height:10px;overflow:hidden'>a<br>b<br>c</div></div><div id=c><div style='max-height:1em;padding:2px;overflow:hidden'>a<br>b<br>c</div></div><div id=d><div style='overflow:hidden'>a<br>b<br>c</div></div><div id=e><div style='max-height:0;overflow:hidden;visibility:collapse'>a<br>b<br>c</div><div>x</div></div></div></body>"#;

#[test]
fn a_column_items_content_height_honours_a_descendants_max_height() {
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
            "String(['a','b','c','d','e'].map(function (i) { var r = document.getElementById(i).getBoundingClientRect(); \
             return i + ':' + r.top + ':' + r.height; }).join(' '))",
        )
        .unwrap();
    let got = value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value);
    assert_eq!(got, "a:0:0 b:0:10 c:10:20 d:30:54 e:84:18");
}
