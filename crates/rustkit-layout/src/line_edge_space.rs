//! The spaces a soft wrap leaves at the end of one line and the start of the next
//! (css-text-3 §4.1.2). The build settles every other line edge; where a line wraps is known here.

use crate::text_measure::style_spacing_px;
use crate::{measure_text_with_spacing, BoxType, Float, LayoutBox, Position};
use rustkit_css::WhiteSpace;

impl LayoutBox {
    fn on_the_line(&self) -> bool {
        self.float == Float::None && !matches!(self.position, Position::Absolute | Position::Fixed)
    }

    /// The text this box puts first (or last) on its line, through inline boxes; `None` when
    /// something else stands there.
    fn edge_text(&self, end: bool) -> Option<&LayoutBox> {
        match &self.box_type {
            BoxType::Text(_) => Some(self),
            BoxType::Inline if self.style.display == rustkit_css::Display::Inline => {
                let mut on_line = self.children.iter().filter(|c| c.on_the_line());
                if end { on_line.next_back() } else { on_line.next() }?.edge_text(end)
            }
            _ => None,
        }
    }

    /// The width of the collapsible space this box starts (or ends) with.
    pub(crate) fn edge_space(&self, end: bool) -> f32 {
        let Some(run) = self.edge_text(end) else {
            return 0.0;
        };
        let BoxType::Text(text) = &run.box_type else {
            return 0.0;
        };
        let kept = matches!(run.style.white_space, WhiteSpace::Pre | WhiteSpace::PreWrap | WhiteSpace::BreakSpaces);
        if kept || !(if end { text.ends_with(' ') } else { text.starts_with(' ') }) {
            return 0.0;
        }
        run.width_of(" ")
    }

    fn width_of(&self, text: &str) -> f32 {
        let (size, s) = (self.font_size_px(), &self.style);
        let (letter, word) = style_spacing_px(s, size);
        measure_text_with_spacing(text, &s.font_family, size, s.font_weight, s.font_style, letter, word).width
    }

    fn wraps_inside(&self) -> bool {
        self.text_lines.as_ref().is_some_and(|lines| lines.len() > 1) || self.children.iter().any(Self::wraps_inside)
    }

    /// The space at the end of a line holding `boxes`: it hangs, `text-align` does not count it.
    /// An inline that wraps ends its line inside itself. A line the space did not fit on was
    /// closed without all of it: only what the line's width still holds is answered.
    pub(crate) fn line_end_space(boxes: &[LayoutBox]) -> f32 {
        let last = boxes.iter().rev().find(|b| b.on_the_line());
        let Some(last) = last.filter(|b| !(matches!(b.box_type, BoxType::Inline) && b.wraps_inside())) else {
            return 0.0;
        };
        let space = last.edge_space(true);
        let Some(run) = last.edge_text(true).filter(|_| space > 0.0) else {
            return 0.0;
        };
        let (text, width) = match (&run.box_type, run.text_lines.as_ref().and_then(|lines| lines.last())) {
            (_, Some(line)) => (line.text.as_str(), line.width),
            (BoxType::Text(text), None) => (text.as_str(), run.dimensions.content.width),
            _ => return 0.0,
        };
        (width - run.width_of(text.trim_end_matches(' '))).clamp(0.0, space)
    }

    fn edge_text_mut(&mut self) -> Option<&mut LayoutBox> {
        if matches!(self.box_type, BoxType::Text(_)) {
            return Some(self);
        }
        let shares = matches!(self.box_type, BoxType::Inline) && self.style.display == rustkit_css::Display::Inline;
        self.children.iter_mut().find(|c| shares && c.on_the_line())?.edge_text_mut()
    }

    /// Move an inline that starts a wrapped line left by the space it starts with, so that its
    /// text stands at the line's edge. Answers how far. One that wraps inside itself loses the
    /// space from its first line instead.
    pub(crate) fn hang_line_start_space(&mut self) -> f32 {
        let space = self.edge_space(false);
        if space > 0.0 && self.wraps_inside() {
            let lines = self.edge_text_mut().and_then(|run| run.text_lines.as_mut());
            if let Some(first) = lines.filter(|l| l.len() > 1).and_then(|l| l.first_mut()).filter(|l| l.text.starts_with(' ')) {
                first.text = first.text.trim_start_matches(' ').to_string();
                first.width = (first.width - space).max(0.0);
            }
            return 0.0;
        }
        if space > 0.0 {
            crate::flex::translate_subtree(self, -space, 0.0);
        }
        space
    }
}
