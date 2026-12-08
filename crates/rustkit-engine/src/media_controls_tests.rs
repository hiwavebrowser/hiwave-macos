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

/// A headless view with `html` loaded and its live turns run, so the controls are built.
fn load(html: &str) -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds {
            x: 0,
            y: 0,
            width: 800,
            height: 600,
        })
        .expect("view");
    engine.load_html(view, html).expect("load_html");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for _ in 0..4 {
        rt.block_on(engine.pump_live(view, 16));
    }
    engine.relayout(view).expect("relayout");
    (engine, view)
}

/// The receipt's page around `markup`: the element at the origin, `display: block`.
fn page(markup: &str) -> String {
    format!("<!doctype html><style>html,body{{margin:0;background:#fff}}#m{{display:block}}</style>{markup}")
}

/// Each `pseudo` part of #m's controls that has a box, with its border box relative to
/// #m's content box.
fn our_parts(engine: &Engine, view: EngineViewId) -> Vec<(String, [f64; 4])> {
    let v = engine.views.get(&view).unwrap();
    let doc = v.document.clone().unwrap();
    let layout = v.layout.clone().expect("layout");
    let host = doc.get_element_by_id("m").expect("#m");
    let host_box = find_box(&layout, host.id.raw()).expect("#m has a box");
    let (ox, oy) = (host_box.dimensions.content.x, host_box.dimensions.content.y);
    let root = host
        .shadow_root()
        .expect("the media element has no controls shadow root");
    let mut nodes = Vec::new();
    parts(&root, &mut nodes);
    nodes
        .into_iter()
        .filter_map(|(name, n)| {
            let b = find_box(&layout, n.id.raw())?;
            if b.style.display == rustkit_css::Display::None {
                return None;
            }
            let r = b.dimensions.border_box();
            Some((
                name,
                [
                    (r.x - ox) as f64,
                    (r.y - oy) as f64,
                    r.width as f64,
                    r.height as f64,
                ],
            ))
        })
        .collect()
}

/// Compare `wanted` parts with Chrome's `chrome` (pseudo -> box): each within 0.5 px, and
/// a part Chrome does not render has no box.
fn compare(
    label: &str,
    ours: &[(String, [f64; 4])],
    chrome: &HashMap<String, [f64; 4]>,
    wanted: &[&str],
    failures: &mut Vec<String>,
) {
    for name in wanted {
        let got = ours.iter().find(|(p, _)| p == name).map(|(_, b)| *b);
        match (got, chrome.get(*name)) {
            (Some(g), Some(w)) => {
                if g.iter().zip(w).any(|(a, b)| (a - b).abs() > 0.5) {
                    failures.push(format!("{label} {name}: {g:?}, Chrome {w:?}"));
                }
            }
            (None, Some(w)) => failures.push(format!("{label} {name}: no box, Chrome {w:?}")),
            (Some(g), None) => failures.push(format!("{label} {name}: {g:?}, Chrome renders none")),
            (None, None) => {}
        }
    }
}

fn receipt() -> serde_json::Value {
    let receipt: serde_json::Value = serde_json::from_str(RECEIPT).unwrap();
    assert_eq!(receipt["chrome"], "148.0.7778.216");
    receipt
}

/// Lay out the receipt's page for `label` and compare the parts' boxes with Chrome's.
fn check(label: &str, wanted: &[&str]) {
    let receipt = receipt();
    let case = &receipt["cases"][label];
    assert!(case.is_object(), "no case {label:?}");
    let (engine, view) = load(&page(case["markup"].as_str().unwrap()));
    let ours = our_parts(&engine, view);
    let chrome: HashMap<String, [f64; 4]> = case["parts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| {
            let name = p["pseudo"].as_str()?;
            let b = p["box"].as_array()?;
            Some((
                name.to_string(),
                [0, 1, 2, 3].map(|i| b[i].as_f64().unwrap()),
            ))
        })
        .collect();
    let mut failures = Vec::new();
    compare(label, &ours, &chrome, wanted, &mut failures);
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

/// Chrome's narrow-width rule, at every width of the receipt's sweep (a 1 px sweep around
/// each threshold): which parts show, and where. Not followed: below 50 px (video) and
/// 80 px (audio) Chrome centres an overflowing bar, so it overhangs the left edge.
#[test]
fn the_parts_chrome_keeps_at_each_width() {
    let receipt = receipt();
    let mut failures = Vec::new();
    let sweep = receipt["sweep"].as_object().unwrap();
    for (label, case) in sweep {
        let width: u32 = label.rsplit("-w").next().unwrap().parse().unwrap();
        // The cases with a source wait for its metadata; those are pinned in M1 step 5's
        // next slice, with the time display's text.
        let floor = if label.starts_with("audio") { 80 } else { 50 };
        if width < floor || label.starts_with("video-src") {
            continue;
        }
        let (engine, view) = load(&page(case["markup"].as_str().unwrap()));
        let ours = our_parts(&engine, view);
        let chrome: HashMap<String, [f64; 4]> = case["kept"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| {
                let b = k[1].as_array().unwrap();
                (
                    k[0].as_str().unwrap().to_string(),
                    [0, 1, 2, 3].map(|i| b[i].as_f64().unwrap()),
                )
            })
            .collect();
        let wanted = if label.starts_with("video") {
            VIDEO_PARTS
        } else {
            AUDIO_PARTS
        };
        compare(label, &ours, &chrome, wanted, &mut failures);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// An inline `<video controls>` (the default display) after text: the bar moves with the
/// box the line placed.
#[test]
fn an_inline_video_carries_its_controls() {
    let (engine, view) = load(
        "<!doctype html><style>html,body{margin:0}</style><p style='margin:30px 0 0 0'>ab <video id=m controls></video></p>",
    );
    let ours = our_parts(&engine, view);
    let play = ours
        .iter()
        .find(|(p, _)| p == "-webkit-media-controls-play-button")
        .map(|(_, b)| *b)
        .expect("play button");
    // Chrome 148 (the 300x150 case): play at (0, 78) of the element.
    assert_eq!(play, [0.0, 78.0, 48.0, 48.0]);
}

/// A video as a flex item and as a grid item, after a sibling: the bar moves with it.
#[test]
fn a_flex_or_grid_video_carries_its_controls() {
    for container in [
        "display:flex",
        "display:grid;grid-template-columns:30px 300px",
    ] {
        let (engine, view) = load(&format!(
            "<!doctype html><style>html,body{{margin:0}}</style><div style='{container};padding-top:20px'><span style='width:30px;height:10px'></span><video id=m controls></video></div>"
        ));
        let ours = our_parts(&engine, view);
        let play = ours
            .iter()
            .find(|(p, _)| p == "-webkit-media-controls-play-button")
            .map(|(_, b)| *b);
        assert_eq!(play, Some([0.0, 78.0, 48.0, 48.0]), "{container}");
    }
}

fn script(engine: &mut Engine, view: EngineViewId, js: &str) -> String {
    engine.execute_script(view, js).unwrap()
}

/// The controls are the user agent's: script sees no shadow root, cannot attach one,
/// sees no children, and its MutationObserver hears nothing when they update. A click on
/// the play button calls the element's public `play()`, and a listener on the document
/// sees the media element as the target.
#[test]
fn the_controls_are_closed_and_drive_the_public_api() {
    let (mut engine, view) = load(&page(
        "<video id=m controls></video><script>\
         var log = [];\
         HTMLMediaElement.prototype.play = function () { log.push('play:' + this.id); return Promise.resolve(); };\
         document.addEventListener('click', function (e) { log.push('click:' + e.target.id); });\
         var records = 0;\
         new MutationObserver(function (r) { records += r.length; })\
             .observe(document, { subtree: true, childList: true, attributes: true, characterData: true });\
         </script>",
    ));
    assert_eq!(
        script(
            &mut engine,
            view,
            "var m = document.getElementById('m'); var thrown = '';\
             try { m.attachShadow({mode: 'open'}); } catch (e) { thrown = e.name; }\
             String([m.shadowRoot === null, m.childNodes.length, thrown])"
        ),
        "String(\"true,0,NotSupportedError\")"
    );
    // The play button of the 300x150 bar: (0, 78) 48x48.
    engine.click_at_point(view, 24.0, 102.0);
    script(
        &mut engine,
        view,
        "document.getElementById('m').dispatchEvent(new Event('timeupdate'))",
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(engine.pump_live(view, 16));
    assert_eq!(
        script(&mut engine, view, "String(log.join() + ';' + records)"),
        "String(\"play:m,click:m;0\")"
    );
}

/// The bar paints: the empty video's dark backdrop, the audio panel and its scrubber
/// track, at the colours of Chrome's PNGs (`media_controls_video-empty.png`,
/// `media_controls_audio-empty.png`).
#[test]
fn the_bar_paints_chromes_colours() {
    fn pixel(engine: &mut Engine, view: EngineViewId, x: u32, y: u32) -> [u8; 3] {
        engine.render_view(view).expect("render");
        let (w, _, rgba) = engine.frame_rgba(view).expect("frame");
        let i = ((y * w + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    }
    let close = |got: [u8; 3], want: [u8; 3]| got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 6);
    let (mut engine, view) = load(&page("<video id=m controls></video>"));
    let got = pixel(&mut engine, view, 150, 40);
    assert!(
        close(got, [51, 51, 51]),
        "video backdrop {got:?}, Chrome (51, 51, 51)"
    );
    let (mut engine, view) = load(&page("<audio id=m controls></audio>"));
    let got = pixel(&mut engine, view, 150, 5);
    assert!(
        close(got, [241, 243, 244]),
        "audio panel {got:?}, Chrome (241, 243, 244)"
    );
    let got = pixel(&mut engine, view, 150, 27);
    assert!(
        close(got, [193, 194, 195]),
        "audio track {got:?}, Chrome (193, 194, 195)"
    );
}
