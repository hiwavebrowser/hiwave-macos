//! MSE frames (MEDIA-AVF M2): a paused `<video>` fed by a MediaSource paints the frame
//! at its current position, decoded from the SourceBuffer's coded frames: nothing after
//! the init segment alone, frame 0 once the first media segment is in, frame 15 after a
//! seek to 1.55 s, under `object-fit` as a file's frame paints.
//!
//! Oracle: Chrome for Testing 148.0.7778.216 through
//! `tools/parity_oracle/media_mse_frame_log.mjs`, receipt
//! `docs/diagnostics/2026-12-07/media_mse_frame_cft148.json` (two runs, identical). The
//! page runs the oracle's recorder (`tools/parity_oracle/media_mse_rig.js`) on the same
//! fixtures (`fixtures/media/mse/av`: 10 fps, frame n a solid colour, index n % 10) and
//! the same case script; the screenshot points are compared within [`TOLERANCE`] per
//! channel (both browsers decode with VideoToolbox; the largest difference measured is
//! 5, at the edges where the scaled frame blends).
//!
//! Run by the headless engine suite (`cargo test -p rustkit-engine --lib --features
//! headless media_mse_frame_tests`).

use super::*;
use crate::media_fetch_tests::{needs_decoder, serve_media};

const RECEIPT: &str =
    include_str!("../../../../docs/diagnostics/2026-12-07/media_mse_frame_cft148.json");
const RIG: &str = include_str!("../../../../tools/parity_oracle/media_mse_rig.js");
const AV: &str = "video/mp4; codecs=\"avc1.42E01E, mp4a.40.2\"";
/// The largest per-channel difference from Chrome's pixel a point may have.
const TOLERANCE: i32 = 8;

fn fixture(dir: &str, name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../fixtures/media/mse/{dir}/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("fixture")
}

struct Page {
    engine: Engine,
    view: EngineViewId,
    rt: tokio::runtime::Runtime,
    _server: crate::media_fetch_tests::MediaServer,
}

impl Page {
    fn open() -> Page {
        needs_decoder();
        let mut routes: Vec<(&'static str, &'static str, Vec<u8>)> = vec![(
            "/",
            "text/html",
            b"<!doctype html><style>html,body{margin:0;background:#fff}video{display:block}</style><body></body>"
                .to_vec(),
        )];
        for name in ["init.mp4", "seg1.m4s", "seg2.m4s"] {
            for dir in ["av", "v128"] {
                let path: &'static str = Box::leak(format!("/{dir}/{name}").into_boxed_str());
                routes.push((path, "application/octet-stream", fixture(dir, name)));
            }
        }
        let server = serve_media(routes);
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine
            .create_headless_view(Bounds {
                x: 0,
                y: 0,
                width: 300,
                height: 200,
            })
            .expect("view");
        let url = url::Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(engine.load_url(view, url)).expect("load_url");
        engine.execute_script(view, RIG).expect("rig");
        Page {
            engine,
            view,
            rt,
            _server: server,
        }
    }

    fn read(&mut self, expr: &str) -> String {
        let value = self
            .engine
            .execute_script(self.view, &format!("String({expr})"))
            .unwrap();
        value
            .strip_prefix("String(\"")
            .and_then(|v| v.strip_suffix("\")"))
            .unwrap_or(&value)
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
    }

    fn pump(&mut self) {
        self.rt.block_on(self.engine.pump_live(self.view, 16));
    }

    /// Run the oracle's case script to its result, pumping the live loop for up to 10 s.
    /// `then`: script run after the seek.
    fn case(&mut self, style: &str, segments: &[String], seek: Option<f64>, then: &str) -> serde_json::Value {
        let body = format!(
            "const rig = new Rig(); window.__rig = rig; rig.v.style.cssText = {style:?};\
             await rig.open(); rig.add(AV); await rig.append(0, '/av/init.mp4');\
             for (const s of {segments:?}) await rig.append(0, `/av/${{s}}.m4s`);\
             const seek = {seek};\
             if (seek !== null) {{ const seeked = rig.until('seeked', 3000); rig.v.currentTime = seek; await seeked; }}\
             const sleep = (ms) => new Promise((r) => setTimeout(r, ms));\
             await (async () => {{ {then} }})();\
             await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));\
             const r = rig.v.getBoundingClientRect();\
             return {{ rs: rig.v.readyState, t: rig.v.currentTime, box: [r.x, r.y, r.width, r.height] }};",
            seek = seek.map_or("null".to_string(), |s| s.to_string()),
        );
        self.run(&body)
    }

    /// An async function body taking `AV`, to its result.
    fn run(&mut self, body: &str) -> serde_json::Value {
        let script = format!(
            "window.__out = undefined; (async (AV) => {{ {body} }})({AV:?}).then(\
             (r) => {{ window.__out = JSON.stringify(r); }}, \
             (e) => {{ window.__out = JSON.stringify({{ failed: String(e) }}); }}); 0"
        );
        self.engine
            .execute_script(self.view, &script)
            .expect("case");
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_secs(10) {
            self.pump();
            if self.read("window.__out !== undefined") == "true" {
                let out = self.read("window.__out");
                // As the oracle waits 200 ms before its screenshot.
                for _ in 0..4 {
                    self.pump();
                }
                return serde_json::from_str(&out).expect("case result");
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!(
            "the case never finished; log so far: {}",
            self.read("JSON.stringify(window.__rig ? __rig.log : null)")
        );
    }

    /// The presented frame, as (width, RGB rows).
    fn pixels(&mut self) -> (usize, Vec<u8>) {
        let path = std::env::temp_dir().join(format!(
            "rustkit-mse-frame-{}-{:?}.ppm",
            std::process::id(),
            std::thread::current().id(),
        ));
        self.engine
            .capture_frame(self.view, path.to_str().unwrap())
            .expect("capture");
        let ppm = std::fs::read(&path).expect("frame");
        let _ = std::fs::remove_file(&path);
        let mut fields = Vec::new();
        let mut pos = 0;
        while fields.len() < 4 {
            let start = pos;
            while !ppm[pos].is_ascii_whitespace() {
                pos += 1;
            }
            fields.push(std::str::from_utf8(&ppm[start..pos]).unwrap().to_string());
            pos += 1;
        }
        (fields[1].parse().unwrap(), ppm[pos..].to_vec())
    }
}

fn rgb(value: &serde_json::Value) -> [u8; 3] {
    let v: Vec<u8> = serde_json::from_value(value.clone()).expect("rgb");
    [v[0], v[1], v[2]]
}

/// Play `label` of the receipt: the case, what the page says and the page.
fn play_case(label: &str) -> (serde_json::Value, serde_json::Value, Page) {
    let receipt: serde_json::Value = serde_json::from_str(RECEIPT).unwrap();
    assert_eq!(receipt["chrome"], "148.0.7778.216");
    let case = receipt["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["label"] == label)
        .expect("case")
        .clone();
    let segments: Vec<String> = serde_json::from_value(case["segments"].clone()).unwrap();
    let mut page = Page::open();
    let ours = page.case(
        case["style"].as_str().unwrap(),
        &segments,
        case["seek"].as_f64(),
        case["then"].as_str().unwrap_or(""),
    );
    (case, ours, page)
}

fn check(label: &str) {
    let (case, ours, mut page) = play_case(label);
    let mut failures = Vec::new();
    for key in ["t", "box"] {
        if ours[key] != case[key] {
            failures.push(format!("{key}: ours {}, Chrome {}", ours[key], case[key]));
        }
    }
    let (width, rgb_rows) = page.pixels();
    for point in case["points"].as_array().unwrap() {
        let (x, y) = (
            point["x"].as_u64().unwrap() as usize,
            point["y"].as_u64().unwrap() as usize,
        );
        let at = (y * width + x) * 3;
        let got = [rgb_rows[at], rgb_rows[at + 1], rgb_rows[at + 2]];
        let want = rgb(&point["rgb"]);
        if (0..3).any(|i| (got[i] as i32 - want[i] as i32).abs() > TOLERANCE) {
            failures.push(format!("({x},{y}): ours {got:?}, Chrome {want:?}"));
        }
    }
    assert!(failures.is_empty(), "{label}: {failures:#?}");
}

#[test]
fn the_init_segment_alone_paints_nothing() {
    check("init-only");
}

#[test]
fn the_first_media_segment_paints_frame_0() {
    check("seg1");
}

#[test]
fn a_seek_paints_the_frame_at_the_new_position() {
    check("seg1-2-seek-1.55");
}

/// Until a seek the picture stays, whatever is appended in its place.
#[test]
fn other_data_at_the_position_leaves_the_picture_shown() {
    check("seg1-seek-0.55-replaced");
    check("seg1-seek-0.55-replaced-later");
}

/// The same after a seek in that frame, which gives no new picture.
#[test]
fn other_data_after_a_seek_in_the_shown_frame_leaves_it_shown() {
    check("seg1-seek-0.55-again-replaced-later");
}

#[test]
fn data_that_comes_later_is_shown_at_the_position() {
    check("seek-1.55-before-the-data");
}

/// A known difference: the data ran out in frame 9 and the video was paused there. With more data Chrome 148
/// shows frame 10 (red), which is ahead of its position; we keep frame 9, the one at the position. Fails when
/// either changes.
#[test]
fn more_data_after_a_stop_at_its_end_keeps_the_frame_at_the_position() {
    let (case, ours, mut page) = play_case("stopped-at-the-end-of-the-data");
    let near = |got: [u8; 3], want: [u8; 3]| got.iter().zip(want).all(|(g, w)| g.abs_diff(w) as i32 <= TOLERANCE);
    assert!(ours["t"].as_f64().is_some_and(|t| (0.95..1.048).contains(&t)), "not in frame 9: {ours}");
    let (width, rows) = page.pixels();
    for point in &case["points"].as_array().unwrap()[..3] {
        let (x, y) = (point["x"].as_u64().unwrap() as usize, point["y"].as_u64().unwrap() as usize);
        let at = (y * width + x) * 3;
        let got = [rows[at], rows[at + 1], rows[at + 2]];
        assert!(near(got, [128, 0, 255]), "({x},{y}): ours {got:?}, no longer frame 9");
        assert!(near(rgb(&point["rgb"]), [255, 0, 0]), "({x},{y}): Chrome no longer shows frame 10");
    }
}

/// A source of another size (fixture v128, red at first too), at 0 as the one before it.
#[test]
fn another_source_shows_its_own_picture_at_the_same_position() {
    let mut page = Page::open();
    let then = "const on = (e, type) => new Promise((r) => e.addEventListener(type, r, { once: true }));\
         const ms = new MediaSource(), open = on(ms, 'sourceopen'); rig.v.src = URL.createObjectURL(ms); await open;\
         const sb = ms.addSourceBuffer('video/mp4; codecs=avc1.42E01E');\
         for (const f of ['init.mp4', 'seg1.m4s']) {\
           const data = await (await fetch('/v128/' + f)).arrayBuffer(), done = on(sb, 'updateend');\
           sb.appendBuffer(data); await done;\
         }\
         ms.endOfStream(); for (let n = 0; n < 50 && rig.v.readyState < 2; n++) await sleep(20);";
    let ours = page.case("", &["seg1".to_string()], None, then);
    assert_eq!(ours["box"], serde_json::json!([0, 0, 128, 96]));
    let (width, rows) = page.pixels();
    let at = (24 * width + 100) * 3;
    let got = [rows[at], rows[at + 1], rows[at + 2]];
    assert!(got.iter().zip([255u8, 0, 0]).all(|(g, w)| g.abs_diff(w) <= 24), "beside the old one's box: {got:?}");
}

#[test]
fn a_frame_is_contained_in_a_wider_box() {
    check("seg1-contain");
}

/// Another frame in the place of the one shown, at the same time: a seek to where the video stands shows it.
#[test]
fn a_seek_to_the_same_time_paints_the_frame_that_took_the_others_place() {
    let mut page = Page::open();
    let body = |then: &str| {
        format!(
            "{then} const seeked = rig.until('seeked', 3000); rig.v.currentTime = 0.55; await seeked; \
             await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); return rig.v.currentTime;"
        )
    };
    let mut frame = |then: &str| {
        assert_eq!(page.run(&body(then)), 0.55);
        let (width, rows) = page.pixels();
        let at = (24 * width + 32) * 3;
        [rows[at], rows[at + 1], rows[at + 2]]
    };
    let near = |got: [u8; 3], want: [u8; 3]| got.iter().zip(want).all(|(g, w)| i32::from(g.abs_diff(w)) <= 2 * TOLERANCE);
    let before = frame(
        "const rig = new Rig(); window.__rig = rig; await rig.open(); rig.add(AV); \
         await rig.append(0, '/av/init.mp4'); await rig.append(0, '/av/seg1.m4s');",
    );
    assert!(near(before, [255, 0, 255]), "frame 5: {before:?}");
    let after = frame("const rig = window.__rig; rig.sbs[0].timestampOffset = 0.5; await rig.append(0, '/av/seg1.m4s');");
    assert!(near(after, [255, 0, 0]), "frame 0, moved to 0.5 s: {after:?}");
}

#[test]
fn a_frame_covers_a_wider_box() {
    check("seg1-2-seek-1.55-cover");
}
