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

/// cnn's real loop shape (the replay of 2026-12-06: 139 of its 213 forced reads): an attribute no
/// rule reads is written, then `innerText` (which needs the layout) is read. Nothing a build reads
/// changed, so after the task's first read each read builds nothing. `writes` attributes are
/// written per read: 20 a read past 200 reads overflows the task's mutation log (4,096 records),
/// which must not end it (the replay: one overflow, then 130 full builds).
fn attribute_loop(reads: usize, writes: usize) -> String {
    format!(
        "window.__answers = []; var h = document.querySelector('.hl');\
         for (var i = 0; i < {reads}; i++) {{\
           for (var k = 0; k < {writes}; k++) h.setAttribute('data-k' + k, i);\
           window.__answers.push(h.innerText.length + ':' + h.offsetHeight);\
         }}\
         window.__reads = {reads};"
    )
}

fn run_script(mode: forced_splice::Mode, script: &str) -> (String, u64, u64) {
    forced_splice::set_mode_for_test(Some(mode));
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    engine.load_html(view, &page()).expect("load_html");
    let total: u64 = engine
        .execute_script(view, "String(document.getElementsByTagName('*').length)")
        .expect("count")
        .trim_matches(|c: char| !c.is_ascii_digit())
        .parse()
        .expect("element count");
    let before = forced_layout_elements();
    engine.execute_script(view, script).expect("loop");
    let elements = forced_layout_elements().wrapping_sub(before);
    let answers = engine.execute_script(view, "JSON.stringify(window.__answers)").expect("answers");
    forced_splice::set_mode_for_test(None);
    (answers, elements, total)
}

#[test]
fn an_attribute_no_rule_reads_then_a_read_builds_nothing_after_the_first() {
    let reads = 40;
    let (answers, elements, total) = run_script(forced_splice::Mode::On, &attribute_loop(reads, 1));
    assert!(
        elements <= total,
        "{elements} elements built over {reads} reads in a {total}-element page: more than the first read's full build"
    );
    let (full, _, _) = run_script(forced_splice::Mode::Off, &attribute_loop(reads, 1));
    assert_eq!(answers, full, "innerText and offsetHeight, read for read");
}

#[test]
fn a_task_log_that_overflows_does_not_end_the_reuse() {
    // 210 reads (under the 256 forced layouts a task may run) of 20 writes each: 4,200 records.
    let reads = 210;
    let (_, elements, total) = run_script(forced_splice::Mode::On, &attribute_loop(reads, 20));
    assert!(
        elements <= total,
        "{elements} elements built over {reads} reads in a {total}-element page once the task's log overflowed"
    );
}

#[test]
fn verify_mode_finds_the_unchanged_reads_unchanged() {
    // Under `cfg(test)` a kept tree that differs from the full build beside it panics.
    let (verified, _, _) = run_script(forced_splice::Mode::Verify, &attribute_loop(12, 1));
    let (full, _, _) = run_script(forced_splice::Mode::Off, &attribute_loop(12, 1));
    assert_eq!(verified, full);
}

/// The reuse trusts the restyle index that a `data-*` attribute no selector names is read by
/// nothing in a build. `content: attr()` would read one without a selector: RustKit computes no
/// `attr()` today (`rustkit_css::content::content_string`), so this page's answers equal a full
/// build's. The day `attr()` is computed, this fails until the index notes the attributes
/// `attr()` reads (Atlas, 2026-12-06: an empty dirty set is trusted only for a write the index
/// provably sees).
#[test]
fn an_attribute_read_by_content_attr_is_not_reused_stale() {
    forced_splice::set_mode_for_test(Some(forced_splice::Mode::On));
    let page = "<!doctype html><html><head><style>body { margin: 0; font: 16px/20px sans-serif }\
                #t::before { content: attr(data-label) }</style></head>\
                <body><div id=t style='width: 120px'>x</div></body></html>";
    let script = "window.__answers = []; var t = document.getElementById('t');\
                  for (var i = 0; i < 6; i++) {\
                    t.setAttribute('data-label', 'a long label that wraps ' + 'w '.repeat(i * 4));\
                    window.__answers.push(t.innerText + ':' + t.offsetHeight);\
                  }";
    let answers = |mode| {
        forced_splice::set_mode_for_test(Some(mode));
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine
            .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
            .expect("view");
        engine.load_html(view, page).expect("load_html");
        engine.execute_script(view, script).expect("loop");
        let got = engine.execute_script(view, "JSON.stringify(window.__answers)").expect("answers");
        forced_splice::set_mode_for_test(None);
        got
    };
    assert_eq!(answers(forced_splice::Mode::On), answers(forced_splice::Mode::Off));
}
