//! REGEXP-STATICS-EMBEDDER (#2168 R1): a `javascript:` link's script is the page's code, so a regex
//! in it sets `RegExp.$1` as in Chrome. It ran as the embedder's (`execute_script`), which leaves the
//! statics alone.

use super::*;
use crate::script_net_tests::serve_routes;

const PAGE: &str = "<!DOCTYPE html><html><body style=\"margin:0\">\
    <a id=\"j\" href=\"javascript:/(j)(s)/.test('js');void 0\" style=\"display:block;width:200px;height:50px\">x</a>\
    <script>/(\\d+)/.test('x42');</script></body></html>";

#[test]
#[cfg(all(target_os = "macos", feature = "headless"))]
fn a_javascript_link_sets_the_pages_regexp_statics() {
    let server = serve_routes(vec![("/", "text/html", PAGE.to_string())]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    let read = |engine: &mut Engine| {
        let got = engine.execute_as_page_script(view, "RegExp.$1 + RegExp.$2").expect("script");
        got.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&got).to_string()
    };
    assert_eq!(read(&mut engine), "42", "the page's own match");
    assert_eq!(engine.follow_link_at_point(view, 20.0, 20.0), None, "a javascript: link loads nothing");
    assert_eq!(read(&mut engine), "js", "the link's script is the page's");
}
