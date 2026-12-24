//! AVIF pictures. Video sites pick the preview picture's format on the server from the User-Agent
//! and send AVIF whatever the request's `Accept` says (a `.jpg` URL answered `image/avif`); every one
//! failed as "Unknown image format" and the list showed grey boxes.
//!
//! Expected values: Chrome for Testing 148.0.7778.216 on the same file
//! (crates/rustkit-codecs/tests/fixtures/avif/chrome-148.json, tools/parity_oracle/avif_log.mjs):
//! `basic.avif` loads at 64x36, and a `<picture>` offering it as `image/avif` picks it. A page
//! engine with the app's settings (`post_load_requests_live`), as the content thread builds it.

use super::*;
use crate::script_net_tests::serve_byte_routes;

const AVIF: &[u8] = include_bytes!("../../../rustkit-codecs/tests/fixtures/avif/basic.avif");
const PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49,
    0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xfc, 0xcf, 0xc0, 0x50, 0x0f, 0x00, 0x04, 0x85, 0x01, 0x80, 0x84, 0xa9, 0x8c,
    0x21, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

const PAGE: &str = r#"<!doctype html><html><body style="margin:0">
<img id="t" src="/vi/a/hq720.jpg?sqp=avif">
<picture><source type="image/avif" srcset="/pic.avif"><img id="p" src="/fallback.png"></picture>
<script>
var t = document.getElementById('t');
window.seen = 'none';
t.onload = function () { window.seen = 'load'; };
t.onerror = function () { window.seen = 'error'; };
</script></body></html>"#;

fn run() -> (String, String, String) {
    let server = serve_byte_routes(vec![
        ("/page", "text/html", PAGE.as_bytes().to_vec()),
        // The preview picture's shape: a `.jpg` URL, an AVIF body.
        ("/vi/a/hq720.jpg?sqp=avif", "image/avif", AVIF.to_vec()),
        ("/pic.avif", "image/avif", AVIF.to_vec()),
        ("/fallback.png", "image/png", PNG_1X1.to_vec()),
    ]);
    let config = EngineConfig { post_load_requests_live: true, ..EngineConfig::default() };
    let mut engine = Engine::new_page(config, None, Arc::new(AtomicU64::new(0))).expect("engine");
    let id = engine.create_page_view(Bounds::new(0, 0, 800, 600)).expect("page view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/page", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(id, url)).expect("load_url");
    for _ in 0..20 {
        rt.block_on(engine.pump_live(id, 20));
    }
    let read = |engine: &mut Engine, js: &str| {
        let out = engine.execute_script(id, js).unwrap();
        out.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&out).trim_matches('"').to_string()
    };
    let img = read(&mut engine, "String([t.complete, t.naturalWidth, t.naturalHeight, window.seen].join())");
    let pic = read(&mut engine, "String(document.getElementById('p').currentSrc.split('/').pop())");
    let accept = server
        .served("/vi/a/hq720.jpg?sqp=avif")
        .first()
        .and_then(|r| r.head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("accept")).map(|(_, v)| v.trim().to_string())))
        .unwrap_or_default();
    (img, pic, accept)
}

#[test]
fn a_preview_picture_sent_as_avif_shows_as_in_chrome() {
    let (img, pic, accept) = run();
    if rustkit_image::avif_decoded() {
        assert_eq!(img, "true,64,36,load", "Chrome 148: the picture loads at its size");
        assert_eq!(pic, "pic.avif", "Chrome 148: a <picture> offering AVIF picks it");
        assert!(accept.starts_with("image/avif,"), "the request says AVIF as Chrome's does: {accept:?}");
    } else {
        assert_eq!(img, "true,0,0,error", "no decoder here: an error, as for any broken picture");
        assert_eq!(pic, "fallback.png", "a <picture> offering AVIF falls back where it cannot be decoded");
        assert!(!accept.contains("avif"), "{accept:?}");
    }
}
