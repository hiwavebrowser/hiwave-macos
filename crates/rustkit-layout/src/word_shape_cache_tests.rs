//! WORD-SHAPE-CACHE: a page's first layout must shape each distinct word about once, not every
//! line, window and painted line.
//!
//! The first pass of census2x's text page and of real prose is mostly shaping (79% of the load's
//! samples on 2.6M characters of prose, 99% on the generated page), and most of that is Core
//! Text's kerning line (`kerning_deltas`, 55-66%). Wrapping shapes an overflow window and then the
//! line, and the display list shapes the line again, each a new string, so the whole text reaches
//! Core Text about three times, although 81-90% of the words on a real-prose page repeat an
//! earlier word (99% on the generated page). Blink shapes simple text word by word through a
//! per-font word cache (CachingWordShaper / ShapeCache).
//!
//! The count here is characters handed to the platform shaper (`platform_shaped_chars`, after
//! every memo), over a layout and a display list. Run by `cargo test -p rustkit-layout` (CI's f1
//! test job).

use super::*;
use crate::text::platform_shaped_chars;

/// Natural prose (from `float_line_wrap_tests`).
const PARA: &str = "A web browser is an application for accessing websites. When a user \
                    requests a web page from a particular website, the browser retrieves \
                    its files from a web server and then displays the page on the user's \
                    screen. Browsers run on a range of devices, including desktops, \
                    laptops, tablets, and smartphones, and the most used one is Chrome.";

const PARAGRAPHS: usize = 150;

/// Paragraph `i`: PARA's words rotated by `i` and numbered, so no two paragraphs (or lines) are
/// the same string but the words are.
fn paragraph(i: usize) -> String {
    let words: Vec<&str> = PARA.split_whitespace().collect();
    let k = i % words.len();
    let rotated: Vec<&str> = words[k..].iter().chain(words[..k].iter()).copied().collect();
    format!("Paragraph {i}: {}", rotated.join(" "))
}

fn page() -> LayoutBox {
    let mut body = LayoutBox::new(BoxType::Block, ComputedStyle::new());
    for i in 0..PARAGRAPHS {
        let mut p = LayoutBox::new(BoxType::Block, ComputedStyle::new());
        p.children = vec![LayoutBox::new(BoxType::Text(paragraph(i)), ComputedStyle::new())];
        body.children.push(p);
    }
    body
}

/// The characters of the page's distinct words (and one space).
fn distinct_word_chars() -> usize {
    let mut seen = std::collections::HashSet::new();
    let mut n = 1;
    for i in 0..PARAGRAPHS {
        for w in paragraph(i).split(' ') {
            if seen.insert(w.to_string()) {
                n += w.chars().count();
            }
        }
    }
    n
}

#[test]
fn a_first_layout_shapes_each_distinct_word_about_once() {
    let mut body = page();
    let total: usize = (0..PARAGRAPHS).map(|i| paragraph(i).chars().count()).sum();
    let words = distinct_word_chars();
    let before = platform_shaped_chars();
    let cb = Dimensions {
        content: Rect::new(0.0, 0.0, 400.0, 0.0),
        ..Default::default()
    };
    let mut mc = MarginCollapseContext::new();
    let mut fc = FloatContext::new();
    body.layout_with_collapse(&cb, &mut mc, &mut fc);
    let list = DisplayList::build(&body);
    assert!(!list.commands.is_empty(), "the page paints");
    let shaped = platform_shaped_chars() - before;
    eprintln!(
        "{PARAGRAPHS} paragraphs, {total} characters, {words} in distinct words: the first \
         layout and display list handed {shaped} characters to the platform shaper"
    );
    // Each distinct word once, a font probe per font (a few hundred characters), and room for
    // text that is not shaped word by word; far below the text's own length.
    assert!(
        shaped <= 4 * words + 2_000,
        "the first layout shaped {shaped} characters through the platform shaper for \
         {words} characters of distinct words ({total} characters of text)"
    );
}
