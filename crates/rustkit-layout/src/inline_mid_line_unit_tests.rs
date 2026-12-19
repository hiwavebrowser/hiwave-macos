//! PRE-WRAP-NEWLINE-AT-INLINE-END (#1497) + PRE-WRAP-NEWLINE-BEFORE-INLINE (#1503): portable
//! pins for `inline_ends_with_preserved_newline`.
//!
//! The engine companions (`pre_wrap_newline_inline_end_tests`, `pre_wrap_newline_before_inline_tests`)
//! are `feature = "headless"` only, so default Linux `--lib` never exercises the helper. Batch 141
//! (#1491) put letter-/word-spacing on the in-flow path and dropped `holds_spaced_text` /
//! `stays_out_of_flow`; those refuse pins are gone with them.

use super::*;
use rustkit_css::{Display, WhiteSpace};

fn text_run(text: &str) -> LayoutBox {
    LayoutBox::new(BoxType::Text(text.into()), ComputedStyle::new())
}

fn inline_holding(child: LayoutBox) -> LayoutBox {
    let mut style = ComputedStyle::new();
    style.display = Display::Inline;
    let mut span = LayoutBox::new(BoxType::Inline, style);
    span.children.push(child);
    span
}

fn pre_wrap_text(text: &str) -> LayoutBox {
    let mut run = text_run(text);
    run.style.white_space = WhiteSpace::PreWrap;
    run
}

#[test]
fn a_preserved_newline_breaks_at_the_inline_end() {
    let mid = pre_wrap_text("a\nb");
    let span_mid = inline_holding(mid);
    assert!(
        !LayoutBox::inline_ends_with_preserved_newline(&span_mid),
        "a mid-run newline does not end the line by itself"
    );

    let ending = pre_wrap_text("4 5\n");
    let span_end = inline_holding(ending);
    assert!(
        LayoutBox::inline_ends_with_preserved_newline(&span_end),
        "`1 2 3<span>\\n4 5\\n</span>6 7 8` must close after the span"
    );

    let nested = inline_holding(inline_holding(pre_wrap_text("x\n")));
    assert!(
        LayoutBox::inline_ends_with_preserved_newline(&nested),
        "the ending newline is found at any inline depth"
    );
}

#[test]
fn a_bare_text_run_ending_in_a_preserved_newline_breaks_the_line() {
    // PRE-WRAP-NEWLINE-BEFORE-INLINE (#1503): in-flow text is in the gate, so
    // `1 2\n<span>4</span>6 7 8` under pre-wrap is 12 / 4678.
    let bare = pre_wrap_text("a\n");
    assert!(
        LayoutBox::inline_ends_with_preserved_newline(&bare),
        "a bare text run that ends with a preserved newline must end the line"
    );

    let mid = pre_wrap_text("a\nb");
    assert!(
        !LayoutBox::inline_ends_with_preserved_newline(&mid),
        "a mid-run newline on bare text still does not end the line alone"
    );
}

#[test]
fn inline_ends_with_preserved_newline_refuses_collapsed_and_out_of_flow() {
    let mut normal = text_run("a\n");
    normal.style.white_space = WhiteSpace::Normal;
    let span_normal = inline_holding(normal);
    assert!(
        !LayoutBox::inline_ends_with_preserved_newline(&span_normal),
        "a collapsed newline must not end the line"
    );

    let mut abs = inline_holding(pre_wrap_text("a\n"));
    abs.position = Position::Absolute;
    assert!(
        !LayoutBox::inline_ends_with_preserved_newline(&abs),
        "an absolute inline is not in the flow break path"
    );

    let mut fixed = inline_holding(pre_wrap_text("a\n"));
    fixed.position = Position::Fixed;
    assert!(!LayoutBox::inline_ends_with_preserved_newline(&fixed));

    let mut abs_text = pre_wrap_text("a\n");
    abs_text.position = Position::Absolute;
    assert!(
        !LayoutBox::inline_ends_with_preserved_newline(&abs_text),
        "absolute bare text is not in the flow break path"
    );
}
