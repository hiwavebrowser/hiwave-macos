//! GRADIENT-TWO-POSITION-STOP: a color stop with two positions
//! (`#c4c4c400 70% 100%`, CSS Images 4 §3.4.3) is two stops of one color.
//! The stop reader took everything before the last space as the color, so
//! `#c4c4c400 70%` failed to parse and the stop was dropped: ebay.com's hero
//! gradient lost its second stop and painted as one flat grey square. Cases:
//! linear, radial and conic (percentages and angles) hard stops, and the
//! ebay shape with opaque colors. Expected pixels (`x,y:r,g,b`) from Chrome
//! for Testing 148.0.7778.216, 800 x 600, sampled away from the stop edges.

use super::*;
use crate::script_net_tests::serve_routes;

const PAGE: &str = "<!doctype html><body style='margin:0;background:#fff'><style>div{position:absolute;width:200px;height:200px}</style><div style='left:0;top:0;height:20px;background:linear-gradient(to right, red 0 50%, blue 50% 100%)'></div><div style='left:0;top:40px;background:radial-gradient(circle closest-side, red 0 40%, blue 40% 100%)'></div><div style='left:220px;top:40px;background:conic-gradient(red 0 25%, lime 25% 50%, blue 50% 100%)'></div><div style='left:440px;top:40px;background:conic-gradient(red 0deg 90deg, blue 90deg 360deg)'></div><div style='left:0;top:260px;background:radial-gradient(circle,#030819 10%,#c4c4c4 70% 100%)'></div></body>";

const POINTS: [(u32, u32); 14] = [
    (40, 10), (160, 10), (100, 140), (100, 80), (100, 180), (380, 80), (380, 200),
    (260, 200), (260, 80), (600, 80), (480, 200), (100, 360), (3, 263), (196, 456),
];

#[test]
fn a_color_stop_with_two_positions_is_two_stops() {
    let server = serve_routes(vec![("/", "text/html", PAGE.to_string())]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    let (w, _h, rgba) = engine.frame_rgba(view).expect("frame");
    let got = POINTS
        .iter()
        .map(|&(x, y)| {
            let i = ((y * w + x) * 4) as usize;
            format!("{x},{y}:{},{},{}", rgba[i], rgba[i + 1], rgba[i + 2])
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(
        got,
        "40,10:255,0,0 160,10:0,0,255 100,140:255,0,0 100,80:0,0,255 100,180:0,0,255 \
         380,80:255,0,0 380,200:0,255,0 260,200:0,0,255 260,80:0,0,255 600,80:255,0,0 \
         480,200:0,0,255 100,360:3,8,25 3,263:196,196,196 196,456:196,196,196"
    );
}
