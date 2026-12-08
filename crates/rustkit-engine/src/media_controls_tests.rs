//! MEDIA-AVF Milestone 1 step 5 (`docs/design/MEDIA_AVF.md` §3.6): `<video controls>` and
//! `<audio controls>` draw a control bar, a closed user-agent shadow tree of ordinary
//! elements laid out inside the media element's box.
//!
//! Oracle: Chrome for Testing 148.0.7778.216 through
//! `tools/parity_oracle/media_controls_log.mjs`, receipt
//! `docs/diagnostics/2026-12-07/media_controls_cft148.json`, which this file reads: the
//! border box of each part of Chrome's controls (by its `pseudo`), relative to the media
//! element, on a page where the element is `display: block` at the origin. RustKit's parts
//! carry the same `pseudo` attribute, so each is compared with Chrome's part of that name;
//! a part Chrome does not render at that size (the narrow-width rule) must have no box.
//!
//! Run by the headless engine suite (`cargo test -p rustkit-engine --lib --features
//! headless media_controls_tests`).

use super::*;

const RECEIPT: &str =
    include_str!("../../../docs/diagnostics/2026-12-07/media_controls_cft148.json");

/// The parts compared. Chrome's other parts (the overlay enclosure, the button spacer,
/// the volume slider's hover background at opacity 0) are layout scaffolding there.
const VIDEO_PARTS: &[&str] = &[
    "-webkit-media-controls",
    "-internal-media-controls-button-panel",
    "-webkit-media-controls-play-button",
    "-webkit-media-controls-current-time-display",
    "-webkit-media-controls-volume-control-container",
    "-webkit-media-controls-mute-button",
    "-webkit-media-controls-fullscreen-button",
    "-internal-media-controls-overflow-button",
    "-webkit-media-controls-timeline",
];
const AUDIO_PARTS: &[&str] = &[
    "-webkit-media-controls",
    "-webkit-media-controls-enclosure",
    "-webkit-media-controls-panel",
    "-webkit-media-controls-play-button",
    "-webkit-media-controls-current-time-display",
    "-webkit-media-controls-time-remaining-display",
    "-webkit-media-controls-timeline",
    "-webkit-media-controls-volume-control-container",
    "-webkit-media-controls-mute-button",
    "-internal-media-controls-overflow-button",
];

fn find_box(b: &LayoutBox, raw: usize) -> Option<&LayoutBox> {
    if b.node_id == Some(raw) {
        return Some(b);
    }
    b.children.iter().find_map(|c| find_box(c, raw))
}

/// Every element of `node`'s subtree that has a `pseudo` attribute.
fn parts(node: &Rc<Node>, out: &mut Vec<(String, Rc<Node>)>) {
    for child in node.children() {
        if let Some(p) = child.get_attribute("pseudo") {
            out.push((p.to_string(), child.clone()));
        }
        parts(&child, out);
    }
}

/// Lay out the receipt's page for `label` and compare the parts' boxes with Chrome's.
fn check(label: &str, wanted: &[&str]) {
    let receipt: serde_json::Value = serde_json::from_str(RECEIPT).unwrap();
    assert_eq!(receipt["chrome"], "148.0.7778.216");
    let case = &receipt["cases"][label];
    assert!(case.is_object(), "no case {label:?}");
    let html = format!(
        "<!doctype html><style>html,body{{margin:0;background:#fff}}#m{{display:block}}</style>{}",
        case["markup"].as_str().unwrap()
    );
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds {
            x: 0,
            y: 0,
            width: 800,
            height: 600,
        })
        .expect("view");
    engine.load_html(view, &html).expect("load_html");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for _ in 0..4 {
        rt.block_on(engine.pump_live(view, 16));
    }
    engine.relayout(view).expect("relayout");

    let v = engine.views.get(&view).unwrap();
    let doc = v.document.clone().unwrap();
    let layout = v.layout.clone().expect("layout");
    let host = doc.get_element_by_id("m").expect("#m");
    let host_box = find_box(&layout, host.id.raw()).expect("#m has a box");
    let (ox, oy) = (host_box.dimensions.content.x, host_box.dimensions.content.y);
    let root = host
        .shadow_root()
        .unwrap_or_else(|| panic!("{label}: the media element has no controls shadow root"));
    let mut ours = Vec::new();
    parts(&root, &mut ours);

    let chrome: HashMap<&str, [f64; 4]> = case["parts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| {
            let name = p["pseudo"].as_str()?;
            let b = p["box"].as_array()?;
            Some((name, [0, 1, 2, 3].map(|i| b[i].as_f64().unwrap())))
        })
        .collect();
    let mut failures = Vec::new();
    for name in wanted {
        let got = ours
            .iter()
            .find(|(p, _)| p == name)
            .and_then(|(_, n)| find_box(&layout, n.id.raw()))
            .filter(|b| b.style.display != rustkit_css::Display::None)
            .map(|b| {
                let r = b.dimensions.border_box();
                [
                    (r.x - ox) as f64,
                    (r.y - oy) as f64,
                    r.width as f64,
                    r.height as f64,
                ]
            });
        match (got, chrome.get(name)) {
            (Some(g), Some(w)) => {
                if g.iter().zip(w).any(|(a, b)| (a - b).abs() > 0.5) {
                    failures.push(format!("{name}: {g:?}, Chrome {w:?}"));
                }
            }
            (None, Some(w)) => failures.push(format!("{name}: no box, Chrome {w:?}")),
            (Some(g), None) => failures.push(format!("{name}: {g:?}, Chrome renders none")),
            (None, None) => {}
        }
    }
    assert!(failures.is_empty(), "{label}:\n{}", failures.join("\n"));
}

/// The full bar at 480 wide: play, time and the buttons at the right, the scrubber
/// under them.
#[test]
fn an_empty_video_480_wide_has_chromes_bar() {
    check("video-empty-480", VIDEO_PARTS);
}

/// At the default 300x150 the bar keeps every button.
#[test]
fn an_empty_video_300_wide_has_chromes_bar() {
    check("video-empty", VIDEO_PARTS);
}

/// At 150 wide Chrome keeps only play, the overflow button and the scrubber.
#[test]
fn an_empty_video_150_wide_drops_the_parts_chrome_drops() {
    check("video-empty-150", VIDEO_PARTS);
}

/// The audio bar: a 300x54 rounded panel.
#[test]
fn an_empty_audio_has_chromes_bar() {
    check("audio-empty", AUDIO_PARTS);
}

/// At 500 wide the audio scrubber takes the extra width.
#[test]
fn an_empty_audio_500_wide_widens_the_scrubber() {
    check("audio-empty-500", AUDIO_PARTS);
}
