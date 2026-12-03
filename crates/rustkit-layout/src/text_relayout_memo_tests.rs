//! TEXT-RELAYOUT: a relayout after a small change must not shape the paragraphs it did not touch.
//!
//! Census2x's text page (2.6M characters, ibm.com's 2x) took about 18 s per small DOM change in
//! HiWave against Chrome's few ms: every layout lays the document out from the root, wrapping shapes
//! every paragraph again (an overflow window and the line, per line), and the display list shapes
//! every line once more. The shaped-text memo (`SHAPED_TEXT_MEMO_BYTES`) holds about 200-350k
//! characters' worth of runs; past that a pass laps it and everything goes back through Core Text.
//!
//! The count here is characters handed to the shaper (`shaped_chars`: every call, memo hit or
//! not), over a layout and a display list, not time. Run by `cargo test -p rustkit-layout` (CI's
//! f1 test job).

use super::*;
use crate::text::shaped_chars;

/// Natural prose (from `float_line_wrap_tests`), made distinct per paragraph.
const PARA: &str = "A web browser is an application for accessing websites. When a user \
                    requests a web page from a particular website, the browser retrieves \
                    its files from a web server and then displays the page on the user's \
                    screen. Browsers run on a range of devices, including desktops, \
                    laptops, tablets, and smartphones, and the most used one is Chrome.";

const PARAGRAPHS: usize = 120;

fn paragraph(i: usize, edited: bool) -> String {
    if edited {
        format!("Paragraph {i}, edited: {PARA}")
    } else {
        format!("Paragraph {i}: {PARA}")
    }
}

/// A fresh box tree (as every engine relayout builds one): a body of `PARAGRAPHS` paragraphs,
/// the `changed` one with new text.
fn page(changed: Option<usize>) -> LayoutBox {
    let mut body = LayoutBox::new(BoxType::Block, ComputedStyle::new());
    for i in 0..PARAGRAPHS {
        let mut p = LayoutBox::new(BoxType::Block, ComputedStyle::new());
        p.children = vec![LayoutBox::new(
            BoxType::Text(paragraph(i, changed == Some(i))),
            ComputedStyle::new(),
        )];
        body.children.push(p);
    }
    body
}

/// Lay `body` out 400px wide and build its display list; the characters shaped doing so, and
/// every text box's lines.
fn pass(mut body: LayoutBox) -> (usize, Vec<Vec<(String, u32, u32)>>) {
    let before = shaped_chars();
    let cb = Dimensions {
        content: Rect::new(0.0, 0.0, 400.0, 0.0),
        ..Default::default()
    };
    let mut mc = MarginCollapseContext::new();
    let mut fc = FloatContext::new();
    body.layout_with_collapse(&cb, &mut mc, &mut fc);
    let list = DisplayList::build(&body);
    assert!(!list.commands.is_empty(), "the page paints");
    let shaped = shaped_chars() - before;
    (shaped, lines_of(&body))
}

/// Each text box's lines: text, width and x offset (as bits: equal means the same layout).
fn lines_of(b: &LayoutBox) -> Vec<Vec<(String, u32, u32)>> {
    fn walk(b: &LayoutBox, out: &mut Vec<Vec<(String, u32, u32)>>) {
        if let (BoxType::Text(_), Some(lines)) = (&b.box_type, &b.text_lines) {
            out.push(
                lines
                    .iter()
                    .map(|l| (l.text.clone(), l.width.to_bits(), l.x_offset.to_bits()))
                    .collect(),
            );
        }
        for c in &b.children {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    walk(b, &mut out);
    out
}

/// Runs `round` until it happens with the web-font generation unchanged (other tests install web
/// fonts on their threads, which drops the text memos).
fn steady<T>(mut round: impl FnMut() -> T) -> T {
    for _ in 0..10 {
        let generation = rustkit_text::webfonts::generation();
        let out = round();
        if rustkit_text::webfonts::generation() == generation {
            return out;
        }
    }
    panic!("the web-font generation never held still");
}

#[test]
fn a_relayout_after_one_paragraph_changed_shapes_only_that_paragraph() {
    let changed = PARAGRAPHS / 2;
    // What laying out and painting the changed paragraph alone shapes, with no memo of it.
    let alone = || {
        let mut body = LayoutBox::new(BoxType::Block, ComputedStyle::new());
        let mut p = LayoutBox::new(BoxType::Block, ComputedStyle::new());
        p.children = vec![LayoutBox::new(
            BoxType::Text(paragraph(changed, true)),
            ComputedStyle::new(),
        )];
        body.children.push(p);
        crate::text::PASS_MEMO_OFF.with(|off| off.set(true));
        let (n, _) = pass(body);
        crate::text::PASS_MEMO_OFF.with(|off| off.set(false));
        n
    };
    let ((first, _), (second, lines), own) = steady(|| {
        let first = pass(page(None));
        let second = pass(page(Some(changed)));
        (first, second, alone())
    });
    eprintln!(
        "{PARAGRAPHS} paragraphs: first pass shaped {first} characters, the relayout after one \
         changed shaped {second}; that paragraph alone, laid out and painted: {own}"
    );
    assert!(
        first > PARAGRAPHS * PARA.len(),
        "the first pass shapes every paragraph: {first}"
    );
    // The changed paragraph is wrapped and painted again (overflow windows, lines, the display
    // list: what it costs alone); the other 119 are not shaped at all.
    assert!(
        second <= own + own / 10,
        "the relayout shaped {second} characters; the changed paragraph alone shapes {own} \
         (the first pass: {first})"
    );
    assert_eq!(lines.len(), PARAGRAPHS, "every paragraph has its lines");
}

/// The display list's commands, as text (equal lists paint the same).
fn painted(body: &LayoutBox) -> Vec<String> {
    DisplayList::build(body)
        .commands
        .iter()
        .map(|c| format!("{c:?}"))
        .collect()
}

fn laid(mut body: LayoutBox, width: f32) -> LayoutBox {
    let cb = Dimensions {
        content: Rect::new(0.0, 0.0, width, 0.0),
        ..Default::default()
    };
    let mut mc = MarginCollapseContext::new();
    let mut fc = FloatContext::new();
    body.layout_with_collapse(&cb, &mut mc, &mut fc);
    body
}

/// Memo off for the closure (the reference).
fn without_memo<T>(f: impl FnOnce() -> T) -> T {
    crate::text::PASS_MEMO_OFF.with(|off| off.set(true));
    let out = f();
    crate::text::PASS_MEMO_OFF.with(|off| off.set(false));
    out
}

#[test]
fn a_relayout_from_the_memo_lays_out_and_paints_as_without_it() {
    let changed = 7;
    let (memo_lines, memo_paint, ref_lines, ref_paint) = steady(|| {
        crate::text::clear_pass_memos();
        crate::begin_layout_pass(1);
        crate::begin_paint_pass(1);
        let first = laid(page(None), 400.0);
        let _ = painted(&first);
        crate::begin_layout_pass(1);
        crate::begin_paint_pass(1);
        let second = laid(page(Some(changed)), 400.0);
        let memo = (lines_of(&second), painted(&second));
        let reference = without_memo(|| {
            let b = laid(page(Some(changed)), 400.0);
            (lines_of(&b), painted(&b))
        });
        (memo.0, memo.1, reference.0, reference.1)
    });
    assert_eq!(memo_lines, ref_lines, "the lines are the uncached wrap's");
    assert_eq!(
        memo_paint, ref_paint,
        "the display list is the uncached one"
    );
}

#[test]
fn a_pass_drops_what_the_pass_before_it_used_and_it_did_not() {
    crate::text::clear_pass_memos();
    let one = |text: &str| {
        let mut body = LayoutBox::new(BoxType::Block, ComputedStyle::new());
        body.children = vec![LayoutBox::new(
            BoxType::Text(text.to_string()),
            ComputedStyle::new(),
        )];
        laid(body, 400.0)
    };
    let a = format!("First page. {PARA}");
    let b = format!("Second page. {PARA}");
    crate::begin_layout_pass(1);
    let _ = one(&a);
    let held_a = crate::text::wrap_memo_bytes();
    assert!(held_a > 0, "the wrap is kept");
    crate::begin_layout_pass(1);
    let _ = one(&b);
    // A's wrap is still held: the pass after it may come back to it.
    assert!(crate::text::wrap_memo_bytes() > held_a);
    crate::begin_layout_pass(1);
    let _ = one(&b);
    let (hits, misses) = crate::text::wrap_memo_counts();
    crate::begin_layout_pass(1);
    // Two passes without A: it is gone, and a layout of it misses.
    let _ = one(&a);
    let (hits2, misses2) = crate::text::wrap_memo_counts();
    assert_eq!((hits2 - hits, misses2 - misses), (0, 1), "A was dropped");
    // Another view's pass in between does not evict this view's entries.
    crate::begin_layout_pass(1);
    let _ = one(&a);
    crate::begin_layout_pass(2);
    let _ = one(&b);
    crate::begin_layout_pass(1);
    let (h0, m0) = crate::text::wrap_memo_counts();
    let _ = one(&a);
    let (h1, m1) = crate::text::wrap_memo_counts();
    assert_eq!(
        (h1 - h0, m1 - m0),
        (1, 0),
        "view 1 keeps its wrap across view 2's pass"
    );
}

#[test]
fn a_new_web_font_set_or_another_size_is_wrapped_and_painted_again() {
    crate::text::clear_pass_memos();
    let sized = |px: f32| {
        let mut s = ComputedStyle::new();
        s.font_size = Length::Px(px);
        let mut body = LayoutBox::new(BoxType::Block, ComputedStyle::new());
        body.children = vec![LayoutBox::new(BoxType::Text(format!("Sized. {PARA}")), s)];
        laid(body, 400.0)
    };
    crate::begin_layout_pass(1);
    crate::begin_paint_pass(1);
    let base = sized(16.0);
    let _ = painted(&base);
    // A page zoom or a font-size change reaches the text as another size: a miss, and the lines
    // are the uncached ones at that size.
    let (_, m0) = crate::text::wrap_memo_counts();
    let zoomed = sized(24.0);
    let (_, m1) = crate::text::wrap_memo_counts();
    assert!(m1 > m0, "another size is wrapped again");
    let reference = without_memo(|| lines_of(&sized(24.0)));
    assert_eq!(lines_of(&zoomed), reference);
    // A web-font set that changes the generation (where a registry exists) drops both memos'
    // answers: the same text is wrapped and its lines shaped again.
    let generation = rustkit_text::webfonts::generation();
    rustkit_text::webfonts::install("text-relayout-memo-generation", &[]);
    if rustkit_text::webfonts::generation() != generation {
        let (_, w0) = crate::text::wrap_memo_counts();
        let (_, l0) = crate::line_run_memo_counts();
        let again = sized(16.0);
        let _ = painted(&again);
        let (_, w1) = crate::text::wrap_memo_counts();
        let (_, l1) = crate::line_run_memo_counts();
        assert!(w1 > w0, "the wrap is not answered under the old fonts");
        assert!(
            l1 > l0,
            "the painted lines are not answered under the old fonts"
        );
    }
    rustkit_text::webfonts::clear();
}
