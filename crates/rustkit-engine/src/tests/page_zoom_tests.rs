//! Page zoom (#988). Before it, the app wrote `document.body.style.zoom`, which nothing read: the
//! percentage moved and the page did not. What Chrome answers is in
//! docs/diagnostics/2026-12-21/page_zoom_cft148.json (tools/parity_oracle/page_zoom_log.mjs).

use super::*;
use crate::page_protocol::{PageCmd, PageEvent, PageInput};
use crate::script_net_tests::serve_routes;

const SIZE: (u32, u32) = (1200, 600);

fn load_as(page: &str, config: EngineConfig, zoom: Option<f32>) -> (Engine, EngineViewId, crate::script_net_tests::Server, tokio::runtime::Runtime) {
    let server = serve_routes(vec![("/", "text/html", page.to_string())]);
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: SIZE.0, height: SIZE.1 }).expect("view");
    if let Some(zoom) = zoom {
        engine.set_view_zoom(view, zoom).unwrap();
    }
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    (engine, view, server, rt)
}

fn load(page: &str) -> (Engine, EngineViewId, crate::script_net_tests::Server, tokio::runtime::Runtime) {
    load_as(page, EngineConfig::default(), None)
}

fn read(engine: &mut Engine, view: EngineViewId, expr: &str) -> String {
    let value = engine.execute_script(view, &format!("String({expr})")).unwrap();
    value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value).to_string()
}

fn pixels(engine: &mut Engine, view: EngineViewId) -> impl Fn(u32, u32) -> [u8; 3] {
    static SERIAL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("page-zoom-{}-{serial}.ppm", std::process::id()));
    engine.capture_frame(view, path.to_str().unwrap()).unwrap();
    let ppm = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    let body = ppm.len() - (SIZE.0 * SIZE.1 * 3) as usize;
    move |x, y| {
        let at = body + ((y * SIZE.0 + x) * 3) as usize;
        [ppm[at], ppm[at + 1], ppm[at + 2]]
    }
}

const PAGE: &str = "<!doctype html><style>body{margin:0}\
    #box{width:100px;height:50px;background:#c00}\
    #pct{width:50%;height:10px} #vw{width:10vw;height:10vh}\
    #wide{display:none} @media (min-width:1000px){#wide{display:block}}\
    #sharp{display:none} @media (min-resolution:1.5dppx){#sharp{display:block}}\
    #fix{position:fixed;right:0;bottom:0;width:40px;height:20px;background:#00c}\
    #tall{height:3000px}</style>\
    <div id=box></div><div id=pct></div><div id=vw></div><div id=wide>w</div><div id=sharp>s</div>\
    <div id=fix></div><div id=tall></div>\
    <script>window.log=[];\
    addEventListener('resize',function(){log.push('resize '+innerWidth+' '+devicePixelRatio)});\
    matchMedia('(min-width:1000px)').addEventListener('change',function(e){log.push('mq '+e.matches)});\
    addEventListener('mousedown',function(e){log.push('down '+[e.clientX,e.clientY,e.target.id])});\
    </script>";

fn rect(engine: &mut Engine, view: EngineViewId, id: &str) -> String {
    read(
        engine,
        view,
        &format!("(function(b){{return [b.x,b.y,b.width,b.height]}})(document.getElementById('{id}').getBoundingClientRect())"),
    )
}

#[test]
fn a_zoomed_page_is_laid_out_in_a_smaller_viewport_and_drawn_larger() {
    let (mut engine, view, _server, _rt) = load(PAGE);
    assert_eq!(rect(&mut engine, view, "box"), "0,0,100,50");
    assert_eq!(read(&mut engine, view, "getComputedStyle(document.getElementById('wide')).display"), "block");

    assert!(engine.set_view_zoom(view, 1.5).unwrap());
    assert_eq!(read(&mut engine, view, "[innerWidth,innerHeight,devicePixelRatio]"), "800,400,1.5");
    assert_eq!(rect(&mut engine, view, "box"), "0,0,100,50", "CSS px do not change");
    assert_eq!(rect(&mut engine, view, "pct"), "0,50,400,10");
    assert_eq!(rect(&mut engine, view, "vw"), "0,60,80,40");
    assert_eq!(rect(&mut engine, view, "fix"), "760,380,40,20");
    assert_eq!(read(&mut engine, view, "getComputedStyle(document.getElementById('wide')).display"), "none");
    assert_eq!(read(&mut engine, view, "getComputedStyle(document.getElementById('sharp')).display"), "block");
    assert_eq!(read(&mut engine, view, "matchMedia('(resolution:1.5dppx)').matches"), "true");
    assert_eq!(read(&mut engine, view, "log.join('|')"), "resize 800 1.5|mq false");

    let at = pixels(&mut engine, view);
    assert_eq!(at(149, 74), [204, 0, 0], "the box is 150 x 75 device px");
    assert_eq!(at(150, 74), [255, 255, 255]);
    assert_eq!(at(149, 75), [255, 255, 255]);
    assert_eq!(at(1199, 599), [0, 0, 204], "the fixed box is in the corner");
    assert_eq!(at(1140, 570), [0, 0, 204]);
    assert_eq!(at(1139, 570), [255, 255, 255]);

    assert!(!engine.set_view_zoom(view, 1.5).unwrap(), "the same zoom is no change");
    assert!(engine.set_view_zoom(view, 1.0).unwrap());
    assert_eq!(read(&mut engine, view, "[innerWidth,innerHeight,devicePixelRatio]"), "1200,600,1");
    assert_eq!(rect(&mut engine, view, "vw"), "0,60,120,60");
}

/// 1200 / 1.1 is not a whole number of CSS px: the layout still reaches the window's edges.
#[test]
fn a_fractional_viewport_reaches_the_edges() {
    let (mut engine, view, _server, _rt) = load(PAGE);
    engine.set_view_zoom(view, 1.1).unwrap();
    assert_eq!(read(&mut engine, view, "[innerWidth,innerHeight]"), "1091,545");
    let at = pixels(&mut engine, view);
    assert_eq!(at(1199, 599), [0, 0, 204]);
    assert_eq!(at(1156, 578), [0, 0, 204]);
}

/// The window's px in, the page's CSS px to script, and the frame back in the window's px.
#[test]
fn input_and_scrolling_are_in_the_windows_pixels() {
    let (mut engine, view, _server, _rt) = load(PAGE);
    engine.set_view_zoom(view, 2.0).unwrap();
    engine.execute_script(view, "log.length = 0").unwrap();
    let (handle, mut page) = crate::connect(engine, view);
    handle.send(PageCmd::Input(PageInput::MouseDown { x: 199.0, y: 99.0, clicks: 1, shift: false }));
    let (reply, _rx) = tokio::sync::oneshot::channel();
    handle.send(PageCmd::Input(PageInput::Scroll { dx: 0.0, dy: -100.0, reply }));
    let (reply, mut rx) = tokio::sync::oneshot::channel();
    handle.send(PageCmd::Eval { script: "String([scrollY, log.join('|')])".into(), reply });
    page.drain(None);
    assert_eq!(rx.try_recv().unwrap().unwrap(), "String(\"50,down 99.5,49.5,box\")");
    let commit = handle
        .drain_events()
        .into_iter()
        .rev()
        .find_map(|event| match event {
            PageEvent::Commit(commit) => Some(commit),
            _ => None,
        })
        .expect("a frame");
    assert_eq!(commit.scroll_offset, (0.0, 100.0));
    assert_eq!(commit.laid_out_for, SIZE);
}

#[test]
fn a_document_starts_at_its_sites_zoom() {
    let zooms = SiteZooms::default();
    zooms.set(&Url::parse("http://127.0.0.1/").unwrap(), 1.25);
    let config = EngineConfig { site_zooms: Some(zooms.clone()), ..Default::default() };
    let (mut engine, view, _server, _rt) = load_as(PAGE, config, None);
    assert_eq!(read(&mut engine, view, "[innerWidth,devicePixelRatio,log.length]"), "960,1.25,0", "from the first script on");
    zooms.set(&Url::parse("http://127.0.0.1/").unwrap(), 2.0);
    assert!(engine.apply_site_zoom(view).unwrap());
    assert_eq!(read(&mut engine, view, "[innerWidth,log.join()]"), "600,resize 600 2");
    // A page of no site is at 100%.
    engine.load_html(view, "<p>x</p>").unwrap();
    assert_eq!(read(&mut engine, view, "[innerWidth,devicePixelRatio]"), "1200,1");
}

/// Without a store the view keeps the zoom it was given across a load.
#[test]
fn a_view_zoomed_before_its_load_loads_zoomed() {
    let (mut engine, view, _server, _rt) = load_as(PAGE, EngineConfig::default(), Some(2.0));
    assert_eq!(read(&mut engine, view, "[innerWidth,devicePixelRatio]"), "600,2");
    assert_eq!(rect(&mut engine, view, "pct"), "0,50,300,10");
}

/// Text is laid out anew, not stretched: a paragraph that fits on one line at 100% wraps at 300%,
/// and its glyphs are rasterised at the larger size (hard edges, not a scaled bitmap's soft ones).
#[test]
fn text_wraps_again_and_stays_sharp() {
    let page = "<!doctype html><style>body{margin:0;font:20px Arial}</style>\
        <p id=p style='margin:0'>HHHH HHHH HHHH HHHH HHHH HHHH HHHH HHHH HHHH HHHH</p>";
    let (mut engine, view, _server, _rt) = load(page);
    let one: f32 = read(&mut engine, view, "document.getElementById('p').offsetHeight").parse().unwrap();
    engine.set_view_zoom(view, 3.0).unwrap();
    let wrapped: f32 = read(&mut engine, view, "document.getElementById('p').offsetHeight").parse().unwrap();
    assert!(wrapped >= 2.0 * one - 2.0, "{one} -> {wrapped}");
    let at = pixels(&mut engine, view);
    // Across the first H's left stem: at most two soft px between white and black.
    let row: Vec<u8> = (0..40).map(|x| at(x, 35)[0]).collect();
    let soft = row.iter().take_while(|v| **v > 20).filter(|v| **v < 235).count();
    assert!(row.iter().any(|v| *v < 20), "{row:?}");
    assert!(soft <= 2, "{row:?}");
}

fn sized_pixels(engine: &mut Engine, view: EngineViewId) -> (usize, usize, Vec<u8>) {
    let vid = engine.views[&view].viewhost_id;
    let (w, h, rgba) = engine.presenter.as_ref().unwrap().read_headless_rgba(vid).unwrap();
    (w as usize, h as usize, rgba)
}

/// A Retina display: the page keeps its CSS size, the surface has four times the pixels, and every
/// one of them is drawn (it was a 1x picture stretched by the system).
#[test]
fn a_retina_page_is_drawn_at_two_device_px_a_point() {
    let page = "<!doctype html><style>body{margin:0}#b{width:100px;height:50px;border:1px solid #c00}\
        #h{width:100px;height:20px;border:0.5px solid #00c}</style><div id=b></div><div id=h></div>";
    let (mut engine, view, _server, _rt) = load(page);
    assert_eq!(read(&mut engine, view, "getComputedStyle(document.getElementById('h')).borderTopWidth"), "1px");
    assert!(engine.set_view_backing(view, 2.0).unwrap());
    assert_eq!(read(&mut engine, view, "[innerWidth,innerHeight,devicePixelRatio]"), "1200,600,2");
    assert_eq!(read(&mut engine, view, "matchMedia('(-webkit-min-device-pixel-ratio:2)').matches"), "true");
    assert_eq!(read(&mut engine, view, "getComputedStyle(document.getElementById('h')).borderTopWidth"), "0.5px");
    engine.render_view(view).unwrap();
    let (w, h, rgba) = sized_pixels(&mut engine, view);
    assert_eq!((w, h), (2400, 1200));
    let red = |x: usize, y: usize| rgba[(y * w + x) * 4 + 1] < 100;
    assert!(red(50, 0) && red(50, 1) && !red(50, 2), "a 1px border is two rows");
    assert!(red(203, 50) && !red(204, 50), "102 px wide is 204 device px");
    // The hairline: one row, at 104.
    assert!(red(50, 104) && !red(50, 105));
    assert!(engine.set_view_backing(view, 1.0).unwrap());
    assert_eq!(read(&mut engine, view, "[innerWidth,devicePixelRatio]"), "1200,1");
}

/// Zoom and display scale multiply, and the window's points stay points.
#[test]
fn zoom_on_a_retina_display() {
    let (mut engine, view, _server, _rt) = load(PAGE);
    engine.set_view_backing(view, 2.0).unwrap();
    engine.set_view_zoom(view, 1.5).unwrap();
    assert_eq!(read(&mut engine, view, "[innerWidth,devicePixelRatio]"), "800,3");
    engine.scroll_view(view, 0.0, -100.0).unwrap();
    engine.render_view(view).unwrap();
    let commit = engine.latest_commit(view).unwrap();
    assert_eq!((commit.scroll_offset, commit.laid_out_for), ((0.0, 150.0), SIZE));
}

/// What Chrome 148 answers on `page_zoom_page.html` at each zoom: the viewport, border widths, text
/// and control heights that snap to device px, boxes sized by the viewport.
// Measures the Mac's own glyphs; elsewhere a letter is a box.
#[cfg(target_os = "macos")]
#[test]
fn chrome_148_at_every_zoom() {
    let chrome: serde_json::Value =
        serde_json::from_str(include_str!("../../../../docs/diagnostics/2026-12-21/page_zoom_cft148.json")).unwrap();
    let probe = include_str!("../../../../tools/parity_oracle/page_zoom_probe.js");
    let page = include_str!("../../../../tools/parity_oracle/page_zoom_page.html");
    let server = serve_routes(vec![("/", "text/html", page.to_string())]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 756, height: 469 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap())).unwrap();
    let mut wrong = Vec::new();
    for want in chrome["zooms"].as_array().unwrap() {
        let zoom = want["zoom"].as_f64().unwrap() as f32;
        engine.set_view_zoom(view, zoom).unwrap();
        let bindings = engine.views[&view].bindings.as_ref().unwrap();
        let got = match bindings.evaluate(&format!("JSON.stringify({probe}())")).unwrap() {
            rustkit_js::JsValue::String(json) => serde_json::from_str::<serde_json::Value>(&json).unwrap(),
            other => panic!("{other:?}"),
        };
        let mut near = |what: String, got: &serde_json::Value, want: &serde_json::Value, within: f64| {
            let number = |v: &serde_json::Value| {
                v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim_end_matches("px").parse().ok()))
            };
            match (number(got), number(want)) {
                (Some(g), Some(w)) if (g - w).abs() <= within => {}
                _ => wrong.push(format!("{zoom}: {what} {got} != {want}")),
            }
        };
        for i in 0..2 {
            near(format!("inner{i}"), &got["inner"][i], &want["inner"][i], 0.0);
        }
        near("dpr".into(), &got["dpr"], &want["dpr"], 1e-4);
        for id in ["b1", "b2", "b3", "bt", "bh", "b15"] {
            near(format!("{id} border"), &got["els"][id]["border"], &want["els"][id]["border"], 6e-3);
        }
        for (id, sides) in [("pct", 2..3), ("vw", 2..4), ("half", 2..3), ("fix", 0..4), ("t1", 2..4), ("t2", 2..4), ("t4", 2..4), ("para", 2..4)] {
            // Times and Helvetica: Chrome raises their ascent by 15% of device px, we by 15% of CSS px
            // (`blink_ascent`, whose result many text memos hold), so a line may be one device px off.
            let raised = matches!(id, "t1" | "t4");
            for i in sides {
                let within = if raised && i == 3 { 1.0 / f64::from(zoom) + 0.1 } else { 0.1 };
                near(format!("{id}[{i}]"), &got["els"][id]["rect"][i], &want["els"][id]["rect"][i], within);
            }
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// Two views of one thread at different scales: each page's script sees its own.
#[test]
fn a_views_script_reads_its_own_pixel_ratio() {
    let (mut engine, view, server, rt) = load(PAGE);
    engine.set_view_backing(view, 2.0).unwrap();
    let other = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).unwrap();
    rt.block_on(engine.load_url(other, Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap())).unwrap();
    let ask = "[devicePixelRatio, matchMedia('(resolution:2dppx)').matches, matchMedia('(resolution:1dppx)').matches]";
    for _ in 0..2 {
        assert_eq!(read(&mut engine, view, ask), "2,true,false");
        assert_eq!(read(&mut engine, other, ask), "1,false,true");
    }
}

/// A 200px heading on a Retina display: its letters are 400 device px of font, more than the 256
/// the glyph atlas used to keep of one, and none of their right or bottom is missing.
// Measures the Mac's own glyphs; elsewhere a letter is a box.
#[cfg(target_os = "macos")]
#[test]
fn a_large_heading_is_whole_on_a_retina_display() {
    let page = "<!doctype html><style>body{margin:0}h1{margin:0;font:200px/1.2 Arial}</style><h1>H</h1>";
    let (mut engine, view, _server, _rt) = load(page);
    engine.set_view_backing(view, 2.0).unwrap();
    engine.render_view(view).unwrap();
    let (w, h, rgba) = sized_pixels(&mut engine, view);
    let ink = |x: usize, y: usize| rgba[(y * w + x) * 4] < 128;
    let rows: Vec<usize> = (0..h).filter(|&y| (0..w).any(|x| ink(x, y))).collect();
    let (top, bottom) = (rows[0], rows[rows.len() - 1]);
    // Arial's capitals are 0.716em tall; its H is about 0.56em from stem to stem.
    assert!((275..=297).contains(&(bottom - top + 1)), "{top}..={bottom}");
    let across: Vec<usize> = (0..w).filter(|&x| ink(x, bottom)).collect();
    let span = across[across.len() - 1] - across[0] + 1;
    assert!((210..=245).contains(&span), "the feet span {span} px");
}
