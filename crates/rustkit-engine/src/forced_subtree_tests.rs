//! REBUILD-SUBTREE-LAYOUT, the cnn case: a page script that clamps a headline writes its text and
//! reads a height back, up to 500 times. Each read is a forced layout. cnn's 2,354 elements were
//! rebuilt whole 230 times (36 s of a 53 s load, ~150 ms each) where Chrome relays out the one
//! dirty block (~0.1 ms).
//!
//! The page below has that shape: about two thousand elements, and a clamp box of definite width and
//! height, so the box's size does not depend on the text written inside it. Two tests:
//!
//! * `the_clamp_loop_reads_what_a_full_build_reads` (correctness, green on develop and it must stay
//!   so): every iteration's answers (`offsetHeight`, `innerText`, `getBoundingClientRect().height`)
//!   equal what a freshly loaded document with that text reads, i.e. a full build.
//! * `a_forced_read_after_a_text_write_lays_out_only_the_dirty_block` (RED on develop): after the
//!   task's first forced read (one full build), the elements laid out per forced read stay in the
//!   dirty block's subtree, far below the document's size.
//!
//! Expected values do not come from Chrome here: the answers are compared with this engine's own
//! full build, and the bound is a count of laid-out elements, which Chrome has no analogue for.
//!
//! Runs in: `cargo test -p rustkit-engine --lib --features headless forced_subtree_tests`
//! (the headless engine suite, gate stage 1).

use super::*;

/// How many words the clamp text starts with, and so how many iterations the loop runs.
const WORDS: usize = 40;

/// 240 cards of nine elements each, then the clamp box: 200 px wide, 60 px tall, clipped. Its child
/// `#t` is auto height, so the loop reads a height that changes with every write while the box (and
/// so every element outside it) keeps its size.
fn page(text: &str) -> String {
    let mut cards = String::new();
    for i in 0..240 {
        cards.push_str(&format!(
            "<div class=card><h3>head {i}</h3><p>one <b>two</b> <i>three</i></p><ul><li>a</li><li>b</li><li>c</li></ul></div>"
        ));
    }
    format!(
        "<!doctype html><html><head><style>\
         body {{ margin: 0 }} .card {{ margin: 2px; padding: 1px }}\
         #clamp {{ width: 200px; height: 60px; overflow: hidden; font: 16px/20px sans-serif }}\
         </style></head><body>{cards}<div id=clamp><div id=t>{text}</div></div></body></html>"
    )
}

fn words(n: usize) -> String {
    (0..n)
        .map(|i| format!("w{i}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn engine_with(html: &str) -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds {
            x: 0,
            y: 0,
            width: 400,
            height: 300,
        })
        .expect("view");
    engine.load_html(view, html).expect("load_html");
    (engine, view)
}

/// `expr` as the string a script reads (the engine prints a string result as `String("...")`).
fn text(engine: &mut Engine, view: EngineViewId, expr: &str) -> String {
    let v = engine
        .execute_script(view, &format!("String({expr})"))
        .expect("script");
    v.strip_prefix("String(\"")
        .and_then(|v| v.strip_suffix("\")"))
        .unwrap_or(&v)
        .to_string()
}

/// What the three reads answer for `#t`, as one string.
const READ: &str =
    "[t.offsetHeight, t.getBoundingClientRect().height, t.innerText.length].join(',')";

fn read(engine: &mut Engine, view: EngineViewId) -> String {
    text(
        engine,
        view,
        &format!("(function(){{ var t = document.getElementById('t'); return {READ}; }})()"),
    )
}

/// The clamp loop as cnn writes it: shorten the text, read the height, until it fits (or the words
/// run out). Returns the answers after each write, in `window.__log`.
const LOOP: &str = "(function(){ var t = document.getElementById('t'); window.__log = [];\
    var w = t.innerText.split(' ');\
    while (w.length > 1) { w.pop(); t.innerText = w.join(' ');\
      window.__log.push([t.offsetHeight, t.getBoundingClientRect().height, t.innerText.length].join(',')); }\
    return window.__log.length; })()";

fn run_loop(engine: &mut Engine, view: EngineViewId) -> (usize, u64) {
    let before = forced_layout_elements();
    let n = text(engine, view, LOOP);
    let laid = forced_layout_elements().wrapping_sub(before);
    let n: usize = n.parse().unwrap_or_else(|_| panic!("loop returned {n}"));
    (n, laid)
}

#[test]
fn the_clamp_loop_reads_what_a_full_build_reads() {
    let (mut engine, view) = engine_with(&page(&words(WORDS)));
    let (n, _) = run_loop(&mut engine, view);
    assert_eq!(n, WORDS - 1, "one read per shortened text");
    let log = text(&mut engine, view, "window.__log.join('|')");
    let answers: Vec<&str> = log.split('|').collect();
    assert_eq!(answers.len(), WORDS - 1);
    for (i, got) in answers.iter().enumerate() {
        // Iteration i left `WORDS - 1 - i` words. A fresh document with that text is a full build.
        let (mut fresh, fview) = engine_with(&page(&words(WORDS - 1 - i)));
        let want = read(&mut fresh, fview);
        assert_eq!(*got, want, "iteration {i}: the loop's read vs a full build");
    }
    // The text really did change the height, so the loop is not reading a constant.
    let first = answers[0].split(',').next().unwrap();
    let last = answers[answers.len() - 1].split(',').next().unwrap();
    assert_ne!(
        first, last,
        "the page must wrap differently across the loop"
    );
}

#[test]
fn a_forced_read_after_a_text_write_lays_out_only_the_dirty_block() {
    let (mut engine, view) = engine_with(&page(&words(WORDS)));
    let total: u64 = text(
        &mut engine,
        view,
        "document.getElementsByTagName('*').length",
    )
    .parse()
    .expect("count");
    assert!(total > 2000, "the page is cnn-sized: {total} elements");
    let (n, laid) = run_loop(&mut engine, view);
    // The task's first forced read has no earlier forced build to splice into and builds the
    // document (at most `total` elements); every later read builds the dirty block. The dirty block
    // is `#t` and what is on its path: a handful. The bound leaves room for the box, its children
    // and anything the splice must re-place; it is far under the document's size, which is what
    // every read lays out today (Atlas, 2026-12-06: reads after the task's first <= 50 each).
    let after_first = laid.saturating_sub(total) / (n as u64 - 1);
    assert!(
        laid <= total + 50 * (n as u64 - 1),
        "{laid} elements laid out over {n} forced reads in a {total}-element page: \
         {after_first} per read after the first, beyond one full build"
    );
}
