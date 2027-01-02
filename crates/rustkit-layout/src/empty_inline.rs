//! Inlines that put nothing in the flow: the empty ones, and those that only hold out-of-flow boxes.

use crate::{BoxType, LayoutBox};
use rustkit_css::{Length, TextAlign};

/// What an inline holds: nothing at all, only out-of-flow boxes that it is the containing block of, or anything else.
#[derive(Clone, Copy, PartialEq)]
enum InlineHolds {
    Nothing,
    Anchored,
    Content,
}

/// How many inlines in one another are looked through for content.
const DEEPEST: usize = 16;

impl LayoutBox {
    /// Whether this is a replaced element that is built as an inline box: it has a size with nothing in it.
    pub(crate) fn is_replaced_inline(&self) -> bool {
        self.identity.as_ref().is_some_and(|i| matches!(i.tag.as_str(), "iframe" | "object" | "embed"))
    }

    /// What this inline holds, in one walk. One nested deeper than `DEEPEST` counts as content: this is asked at every
    /// level of a nest, in every pass. So do a `<wbr>`, which has no box in Chrome either, and an `<area>`, whose place
    /// is its image's. With `edges`, one that has an edge of its own, which makes a line, counts as content (CSS 2.1
    /// §9.4.2).
    fn inline_holds(&self, edges: bool, levels: usize) -> InlineHolds {
        let none = |l: &Length| matches!(l, Length::Auto | Length::Zero | Length::Px(0.0));
        let s = &self.style;
        if !matches!(self.box_type, BoxType::Inline)
            || s.display != rustkit_css::Display::Inline
            || levels == 0
            || !self.is_in_flow_position()
            || self.is_replaced_inline()
            || self.identity.as_ref().is_some_and(|i| matches!(i.tag.as_str(), "wbr" | "area"))
            || (edges
                && ![&s.margin_left, &s.margin_right, &s.padding_left, &s.padding_right, &s.border_left_width, &s.border_right_width]
                    .into_iter()
                    .all(none))
        {
            return InlineHolds::Content;
        }
        let mut holds = InlineHolds::Nothing;
        for c in &self.children {
            match if c.is_in_flow_position() { c.inline_holds(edges, levels - 1) } else { InlineHolds::Anchored } {
                InlineHolds::Content => return InlineHolds::Content,
                InlineHolds::Anchored if s.position == rustkit_css::Position::Static => return InlineHolds::Content,
                InlineHolds::Anchored => holds = InlineHolds::Anchored,
                InlineHolds::Nothing => {}
            }
        }
        holds
    }

    /// An inline that puts nothing in the flow: an empty element or pseudo-element, which has a place that script reads
    /// and a fragment scrolls to, or a positioned one with only out-of-flow boxes in it, their containing block.
    pub fn only_anchors(&self) -> bool {
        self.inline_holds(false, DEEPEST) != InlineHolds::Content
    }

    /// An inline with nothing in it at all, or only such inlines, and no edge that makes a line.
    pub fn is_empty_inline(&self) -> bool {
        self.inline_holds(true, DEEPEST) == InlineHolds::Nothing
    }

    /// `only_anchors`, without an edge of its own that makes a line (CSS 2.1 §9.4.2): the line it
    /// is in hears nothing of it, and margins collapse through it.
    pub fn is_off_the_line(&self) -> bool {
        self.inline_holds(true, DEEPEST) != InlineHolds::Content
    }

    /// Whether nothing in this box takes room or makes a line: it has no children, or only empty inlines.
    pub(crate) fn holds_nothing(&self) -> bool {
        self.children.iter().all(Self::is_empty_inline)
    }

    /// Whether this in-flow box is inline-level: it stands on a line, or ends one.
    fn is_on_a_line(&self) -> bool {
        match self.box_type {
            BoxType::Inline | BoxType::Text(_) | BoxType::LineBreak => true,
            _ => self.style.display == rustkit_css::Display::Inline || self.style.display.is_atomic_inline(),
        }
    }

    /// An empty inline on a line that holds nothing has no height there.
    fn flatten_empty_inline(&mut self) {
        self.dimensions.content.height = 0.0;
        self.children.iter_mut().for_each(Self::flatten_empty_inline);
    }

    /// See `is_inline_level_oof`: the boxes of `inline_oof` that no recorded
    /// line holds are aligned as an empty line of the band they were placed
    /// in.
    pub(crate) fn align_lone_inline_oof(
        children: &mut [LayoutBox],
        inline_oof: &[(usize, f32, bool)],
        line_ranges: &[(usize, usize)],
        text_align: TextAlign,
    ) {
        // From the last to the first, so that what follows each in the flow is known without a walk of its own.
        let (mut seen, mut before_content) = (children.len(), false);
        for &(i, band_width, after_content) in inline_oof.iter().rev() {
            if line_ranges.get(line_ranges.partition_point(|r| r.1 <= i)).is_some_and(|r| r.0 <= i) {
                continue;
            }
            if children[i].is_empty_inline() {
                // The line of a text that wraps is not recorded: it holds something all the same.
                if let Some(next) = children[i + 1..seen].iter().find(|c| c.is_in_flow_child()) {
                    before_content = next.is_on_a_line();
                }
                seen = i + 1;
                if after_content || before_content {
                    let (_, half_leading) = children[i].inline_content_area();
                    children[i].shift_inline_content_area(half_leading);
                    continue;
                }
                children[i].flatten_empty_inline();
            }
            let dx = match text_align {
                TextAlign::Right | TextAlign::End => band_width.max(0.0),
                TextAlign::Center => (band_width / 2.0).max(0.0),
                TextAlign::Start | TextAlign::Left | TextAlign::Justify => 0.0,
            };
            if dx > 0.0 {
                crate::flex::translate_subtree(&mut children[i], dx, 0.0);
            }
        }
    }
}
