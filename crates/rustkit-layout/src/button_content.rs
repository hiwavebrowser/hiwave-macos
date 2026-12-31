//! A `<button>` that is a block container puts its content in the middle of its height
//! (HTML §15.5.3), whatever gave it that height. Content taller than the button starts at its top.

use super::*;

impl LayoutBox {
    /// A `<button>` with elements in it whose content is block or inline flow. A flex or grid one aligns its
    /// items itself, a text-only one is a form control with its own line.
    pub(crate) fn centres_content(&self) -> bool {
        let s = &self.style;
        matches!(self.box_type, BoxType::Block)
            && self.identity.as_ref().is_some_and(|id| id.tag == "button")
            && !s.display.is_flex()
            && !s.display.is_grid()
            && s.webkit_box.is_none()
            && s.writing_mode == rustkit_css::WritingMode::HorizontalTb
    }

    /// Whether margins and floats of its content stay in it (CSS 2.1 §9.4.1).
    pub(crate) fn formats_its_content(&self) -> bool {
        crate::margin_collapse::establishes_bfc(&self.style, self.float) || self.centres_content()
    }

    /// The children were laid out from the top of the content box and take `height`.
    pub(crate) fn note_content_height(&mut self, height: f32) {
        if self.centres_content() {
            self.content_height = height;
        }
    }

    /// How far down the content goes from where the flow put it. Zero once it is there.
    pub(crate) fn content_drop(&self) -> f32 {
        if self.centres_content() {
            ((self.dimensions.content.height - self.content_height) / 2.0).max(0.0)
        } else {
            0.0
        }
    }

    /// Run by the walk after the flow (`lay_out_absolute_boxes`), when the heights are final and before the
    /// absolute boxes this box holds are laid out from their static positions.
    pub(crate) fn centre_content(&mut self) {
        let dy = self.content_drop();
        if dy > 0.0 {
            self.content_height = self.dimensions.content.height;
            self.children.iter_mut().for_each(|c| c.drop_by(dy));
        }
    }

    /// `shift_subtree` down, but for boxes a containing block outside has placed already by its own edges.
    fn drop_by(&mut self, dy: f32) {
        let out_of_flow = matches!(self.position, Position::Absolute | Position::Fixed);
        let auto = |l: &Option<Length>| matches!(l, None | Some(Length::Auto));
        if out_of_flow && !self.awaits_containing_block && !(auto(&self.style.top) && auto(&self.style.bottom)) {
            return;
        }
        self.dimensions.content.y += dy;
        self.children.iter_mut().for_each(|c| c.drop_by(dy));
    }
}
