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
            out.push(lines.iter().map(|l| (l.text.clone(), l.width.to_bits(), l.x_offset.to_bits())).collect());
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
    let ((first, _), (second, lines), edited_chars) = steady(|| {
        let first = pass(page(None));
        let second = pass(page(Some(changed)));
        (first, second, paragraph(changed, true).chars().count())
    });
    eprintln!(
        "{PARAGRAPHS} paragraphs: first pass shaped {first} characters, the relayout after one \
         changed ({edited_chars} characters) shaped {second}"
    );
    assert!(first > PARAGRAPHS * PARA.len(), "the first pass shapes every paragraph: {first}");
    // The changed paragraph is wrapped and painted again (windows, lines and the display list:
    // a few times its length); the other 119 are not shaped at all.
    assert!(
        second <= 4 * edited_chars,
        "the relayout shaped {second} characters for a {edited_chars}-character change \
         (the first pass: {first})"
    );
    assert_eq!(lines.len(), PARAGRAPHS, "every paragraph has its lines");
}
