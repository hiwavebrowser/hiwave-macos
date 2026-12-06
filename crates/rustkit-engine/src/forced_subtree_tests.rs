//! REBUILD-SUBTREE-LAYOUT, the cnn case: a page script that clamps a headline writes (its text, a
//! style, a class) and reads a height back, up to 500 times. Each read is a forced layout. cnn's
//! 2,354 elements were rebuilt whole 230 times (36 s of a 53 s load, ~150 ms each) where Chrome
//! relays out the one dirty block (~0.1 ms).
//!
//! The page has that shape: about two thousand elements and a clamp box whose size does not depend
//! on what is written inside it. A loop writes, then reads, N times. Each case runs two ways:
//!
//! * Correctness (green on develop, and it must stay green): every iteration's answers equal what a
//!   freshly loaded document in that iteration's state reads, i.e. a full build. The fallback cases
//!   (writes that must NOT be spliced: a content-sized box, a display change, a write to body) are
//!   correctness only.
//! * Cost (RED on develop, the splice cases only): the elements laid out by the loop's forced reads
//!   are at most one full build for the task's first read plus `PER_READ_BOUND` for each later one.
//!   Develop lays the whole document out for every read.
//!
//! Expected values are this engine's own full build, not Chrome's (the question is whether a
//! shortcut agrees with the build), and the bound counts laid-out elements, which Chrome has no
//! analogue for.
//!
//! Runs in: `cargo test -p rustkit-engine --lib --features headless forced_subtree_tests`
//! (the headless engine suite, gate stage 1).

use super::*;

/// Iterations of every loop, and so reads per task.
const N: usize = 24;

/// Elements a read after the first may lay out: the dirty block, its children, and what a splice
/// re-places. A document is ~2,200.
const PER_READ_BOUND: u64 = 50;

/// Twelve words, then `n` words, as the text a clamp starts with.
fn words(n: usize) -> String {
    (0..n)
        .map(|i| format!("w{i}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// 240 cards of nine elements each, then the clamp box with its child `#t`. `clamp_css` is the
/// box's rules, `t_attrs` and `body_attrs` are attributes written into the markup.
fn doc(text: &str, clamp_css: &str, t_attrs: &str, body_attrs: &str) -> String {
    let mut cards = String::new();
    for i in 0..240 {
        cards.push_str(&format!(
            "<div class=card><h3>head {i}</h3><p>one <b>two</b> <i>three</i></p><ul><li>a</li><li>b</li><li>c</li></ul></div>"
        ));
    }
    format!(
        "<!doctype html><html><head><style>\
         body {{ margin: 0 }} .card {{ margin: 2px; padding: 1px }}\
         #clamp {{ {clamp_css} }}\
         .s0 {{ font-size: 12px }} .s1 {{ font-size: 16px }} .s2 {{ font-size: 20px }} .s3 {{ font-size: 24px }}\
         </style></head><body {body_attrs}>{cards}<div id=clamp><div id=t {t_attrs}>{text}</div></div></body></html>"
    )
}

/// The definite box: 200 x 60, clipped, its own font.
const DEFINITE: &str = "width: 200px; height: 60px; overflow: hidden; font: 16px/20px sans-serif";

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

/// One loop: the page in state `i`, the write that takes the first page to state `i`, and the read.
struct Case {
    name: &'static str,
    /// The whole document as a fresh load reads it in state `i` (a full build).
    page: fn(usize) -> String,
    /// A statement list run with `i`, `t`, `clamp` in scope: the write.
    write: &'static str,
    /// An expression with the same scope: the read.
    read: &'static str,
}

/// The scope a case's script runs in.
const SCOPE: &str =
    "var t = document.getElementById('t'), clamp = document.getElementById('clamp');";

/// Runs the case's loop in one task. Returns the answers after each write and the elements the
/// task's forced layouts laid out.
fn run_loop(c: &Case) -> (Vec<String>, u64, u64) {
    let (mut engine, view) = engine_with(&(c.page)(0));
    let total: u64 = text(
        &mut engine,
        view,
        "document.getElementsByTagName('*').length",
    )
    .parse()
    .expect("count");
    assert!(
        total > 2000,
        "{}: the page is cnn-sized: {total} elements",
        c.name
    );
    let script = format!(
        "(function(){{ {SCOPE} var log = [];\
           var words = function(n) {{ var a = []; for (var k = 0; k < n; k++) a.push('w' + k); return a.join(' '); }};\
           for (var i = 1; i <= {N}; i++) {{ {write}\n log.push(String({read})); }}\
           return log.join('|'); }})()",
        write = c.write,
        read = c.read
    );
    let before = forced_layout_elements();
    let log = text(&mut engine, view, &script);
    let laid = forced_layout_elements().wrapping_sub(before);
    (log.split('|').map(str::to_string).collect(), laid, total)
}

/// What a fresh load of the case in state `i` reads.
fn full_build(c: &Case, i: usize) -> String {
    let (mut engine, view) = engine_with(&(c.page)(i));
    text(
        &mut engine,
        view,
        &format!("(function(){{ {SCOPE} return {}; }})()", c.read),
    )
}

fn answers_equal_a_full_build(c: &Case) -> Vec<String> {
    let (log, _, _) = run_loop(c);
    assert_eq!(log.len(), N, "{}: one read per write", c.name);
    for (k, got) in log.iter().enumerate() {
        let want = full_build(c, k + 1);
        assert_eq!(
            *got,
            want,
            "{}: iteration {} read vs a full build",
            c.name,
            k + 1
        );
    }
    log
}

fn costs_a_dirty_block_per_read(c: &Case) {
    let (_, laid, total) = run_loop(c);
    let allowed = total + (N as u64 - 1) * PER_READ_BOUND;
    assert!(
        laid <= allowed,
        "{}: {laid} elements laid out over {N} forced reads in a {total}-element page \
         (one full build for the first read plus {PER_READ_BOUND} each is {allowed})",
        c.name
    );
}

fn varies(c: &Case, log: &[String]) {
    assert!(
        log.iter().any(|a| a != &log[0]),
        "{}: the answers must change across the loop: {log:?}",
        c.name
    );
}

// Splice cases: the write is inside a box whose size the content does not decide. State `i` is the
// document after `i` writes, and `i = 0` is the page as loaded.

/// cnn's loop: shorten the text, read the height (and the rect and the text back).
const TEXT: Case = Case {
    name: "text write",
    page: |i| doc(&words(25 - i), DEFINITE, "", ""),
    write: "t.innerText = words(25 - i);",
    read: "[t.offsetHeight, t.getBoundingClientRect().height, t.innerText.length].join(',')",
};

/// cnn's "rect after a style write".
const STYLE: Case = Case {
    name: "style write, rect read",
    page: |i| {
        doc(
            &words(12),
            DEFINITE,
            &format!("style='letter-spacing: {}px'", i as f64 * 0.25),
            "",
        )
    },
    write: "t.style.letterSpacing = (i * 0.25) + 'px';",
    read: "[t.getBoundingClientRect().height, t.offsetHeight].join(',')",
};

/// cnn's "offset after a class write".
const CLASS: Case = Case {
    name: "class write, offset read",
    page: |i| doc(&words(12), DEFINITE, &format!("class='s{}'", i % 4), ""),
    write: "t.className = 's' + (i % 4);",
    read: "t.offsetHeight",
};

// Fallback cases: writes a splice must refuse (the box's own size, its level, or an ancestor
// changes), so the answers have to come from a full build. Correctness only.

/// A content-sized box: its width is the text's, so the write moves the box.
const CONTENT_SIZED: Case = Case {
    name: "text write in a content-sized box",
    page: |i| {
        doc(
            &words(i),
            "display: inline-block; max-width: 300px; font: 16px/20px sans-serif",
            "",
            "",
        )
    },
    write: "t.innerText = words(i);",
    read: "[clamp.offsetWidth, clamp.offsetHeight, t.offsetHeight].join(',')",
};

/// The child changes display (block, inline, none) so its level and presence change.
const DISPLAY: Case = Case {
    name: "display write",
    page: |i| {
        let d = ["block", "inline", "none"][i % 3];
        doc(&words(12), DEFINITE, &format!("style='display: {d}'"), "")
    },
    write: "t.style.display = ['block', 'inline', 'none'][i % 3];",
    read: "[t.offsetHeight, t.offsetWidth, clamp.scrollHeight].join(',')",
};

/// A write to `body`: every font size in the page moves.
const BODY: Case = Case {
    name: "write to body",
    page: |i| {
        doc(
            &words(12),
            "width: 200px; height: 60px; overflow: hidden",
            "",
            &format!("style='font-size: {}px'", 10 + i),
        )
    },
    write: "document.body.style.fontSize = (10 + i) + 'px';",
    read: "[t.offsetHeight, t.getBoundingClientRect().width].join(',')",
};

#[test]
fn a_text_write_then_a_forced_read_reads_what_a_full_build_reads() {
    let log = answers_equal_a_full_build(&TEXT);
    varies(&TEXT, &log);
}

#[test]
fn a_text_write_then_a_forced_read_lays_out_only_the_dirty_block() {
    costs_a_dirty_block_per_read(&TEXT);
}

#[test]
fn a_style_write_then_a_rect_read_reads_what_a_full_build_reads() {
    let log = answers_equal_a_full_build(&STYLE);
    varies(&STYLE, &log);
}

#[test]
fn a_style_write_then_a_rect_read_lays_out_only_the_dirty_block() {
    costs_a_dirty_block_per_read(&STYLE);
}

#[test]
fn a_class_write_then_an_offset_read_reads_what_a_full_build_reads() {
    let log = answers_equal_a_full_build(&CLASS);
    varies(&CLASS, &log);
}

#[test]
fn a_class_write_then_an_offset_read_lays_out_only_the_dirty_block() {
    costs_a_dirty_block_per_read(&CLASS);
}

#[test]
fn a_write_in_a_content_sized_box_reads_what_a_full_build_reads() {
    let log = answers_equal_a_full_build(&CONTENT_SIZED);
    varies(&CONTENT_SIZED, &log);
}

#[test]
fn a_display_write_reads_what_a_full_build_reads() {
    let log = answers_equal_a_full_build(&DISPLAY);
    varies(&DISPLAY, &log);
}

#[test]
fn a_write_to_body_reads_what_a_full_build_reads() {
    let log = answers_equal_a_full_build(&BODY);
    varies(&BODY, &log);
}
