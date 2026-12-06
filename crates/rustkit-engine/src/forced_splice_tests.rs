//! FORCED-SPLICE: cnn.com's line-clamp loop. Per clamped headline the page writes `innerText`
//! and reads `offsetHeight`, up to hundreds of times; each read forced a whole-document build
//! (2,354 elements, ~150 ms) where Chrome relays out the one headline. A forced read after a
//! write inside one block builds that block, not the page, and every answer equals the answer a
//! full build gives.
//!
//! Runs in: `cargo test -p rustkit-engine --lib --features headless forced_splice_tests`
//! (the headless engine suite, gate stage 1).

use super::*;

/// 150 cards of 13 elements each (about 2,000 elements), and 4 headlines of a definite width,
/// each holding a long title that the loop below shortens word by word until it fits two lines.
fn page() -> String {
    let mut html = String::from(
        "<!doctype html><html><head><style>\
         body { margin: 0; font: 16px/20px sans-serif }\
         .card { margin: 4px; padding: 2px; border: 1px solid #ccc }\
         .card span { color: #333 } .card a { color: blue }\
         .hl { width: 180px; margin: 0 0 6px }\
         </style></head><body><div id=heads>",
    );
    for i in 0..4 {
        html.push_str(&format!(
            "<h3 class=hl>Headline {i} with a long title that runs on and on past the two lines this box allows for it</h3>"
        ));
    }
    html.push_str("</div>");
    for i in 0..150 {
        html.push_str(&format!(
            "<div class=card><p><span>a</span><span>b</span><a href=#>c</a></p><ul><li>{i}</li><li>x</li>\
             <li>y</li></ul><div><em>e</em><strong>s</strong><b>b</b></div></div>"
        ));
    }
    html.push_str("</body></html>");
    html
}

/// The page's clamp: per headline, drop the last word and read the height until it fits 40 px.
/// Every height read goes into `__heights`, so two runs can be compared answer for answer.
const CLAMP: &str = "window.__heights = [];\
    document.querySelectorAll('.hl').forEach(function (e) {\
      var guard = 0;\
      while (e.offsetHeight > 40 && guard++ < 40) {\
        window.__heights.push(e.offsetHeight);\
        e.innerText = e.innerText.replace(/\\s*\\S+$/, '');\
      }\
      window.__heights.push(e.offsetHeight);\
    });\
    window.__reads = window.__heights.length;";

fn run(mode: forced_splice::Mode) -> (String, u64, u64) {
    forced_splice::set_mode_for_test(Some(mode));
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    engine.load_html(view, &page()).expect("load_html");
    let before = forced_layout_elements();
    engine.execute_script(view, CLAMP).expect("clamp");
    let elements = forced_layout_elements().wrapping_sub(before);
    let heights = engine.execute_script(view, "JSON.stringify(window.__heights)").expect("heights");
    let reads = engine.execute_script(view, "String(window.__reads)").expect("reads");
    let reads: u64 = reads.trim_matches(|c: char| !c.is_ascii_digit()).parse().expect("reads count");
    forced_splice::set_mode_for_test(None);
    (heights, elements, reads)
}

#[test]
fn a_clamp_loop_read_builds_the_headline_not_the_page() {
    let (_, full_elements, reads) = run(forced_splice::Mode::Off);
    let (_, elements, spliced_reads) = run(forced_splice::Mode::On);
    assert_eq!(reads, spliced_reads, "the same loop");
    assert!(reads > 30, "the loop reads many times ({reads})");
    // Kept short (4 headlines): the GPU test guard allows a test 120 s, and a debug build of the
    // full-build arm takes about 0.4 s a read.
    let per_read_full = full_elements / reads;
    assert!(per_read_full > 1500, "a full build is the whole page ({per_read_full} per read)");
    // The first read of the task has no kept tree and builds in full; each later one builds the
    // headline written and the elements on its path.
    let per_read = elements / reads;
    assert!(
        per_read < 200,
        "a read after a one-headline write builds {per_read} elements per read ({elements} over {reads} reads); \
         a full build is {per_read_full}"
    );
}

#[test]
fn every_answer_equals_a_full_builds() {
    let (full, _, _) = run(forced_splice::Mode::Off);
    let (spliced, _, _) = run(forced_splice::Mode::On);
    assert_eq!(spliced, full, "offsetHeight read for read");
}

#[test]
fn verify_mode_finds_no_difference_on_the_loop() {
    // Under `cfg(test)` a splice that differs from the full build beside it panics.
    let (verified, _, _) = run(forced_splice::Mode::Verify);
    let (full, _, _) = run(forced_splice::Mode::Off);
    assert_eq!(verified, full);
}
