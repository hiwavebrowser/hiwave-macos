//! A focused one-line text field follows its caret: typing and moving bring
//! the caret into view, leaving the field shows its start again, and
//! `select()`, `setSelectionRange()` and Cmd+A move nothing (Chrome 148).

use super::*;
use rustkit_layout::forms::{field_scroll, Reveal};

/// The focused field's scroll: `x` px, of the control `node` (raw NodeId).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct FieldScroll {
    pub(crate) node: usize,
    pub(crate) x: f32,
    /// The next relayout brings this character boundary of the value into view.
    pub(crate) reveal: Option<(Reveal, usize)>,
}

/// A text field as its last frame drew it.
pub(crate) struct PaintedField<'a> {
    pub(crate) rect: rustkit_layout::Rect,
    pub(crate) value: &'a str,
    pub(crate) font_size: f32,
    pub(crate) color: rustkit_css::Color,
    pub(crate) border_width: f32,
    pub(crate) family: &'a str,
    pub(crate) weight: u16,
    pub(crate) padding: [f32; 4],
    pub(crate) kind: rustkit_layout::TextControlKind,
    pub(crate) spacing: rustkit_layout::forms::TextInputSpacing,
    pub(crate) scroll_x: f32,
}

impl PaintedField<'_> {
    /// `value` drawn in this field: its map and advances (`text_control_run`).
    pub(crate) fn run(&self, value: &str) -> (Vec<usize>, Vec<f32>) {
        let x = rustkit_renderer::text_control_origin_x(self.rect, self.border_width, self.padding);
        let (_, starts, advances) =
            rustkit_renderer::text_control_run(value, self.spacing, x, self.color, self.font_size, self.family, self.weight);
        (starts, advances)
    }

    /// Where the text drawn at `advances` starts, its scroll included.
    pub(crate) fn text_x(&self, advances: &[f32]) -> f32 {
        let x = rustkit_renderer::text_control_origin_x(self.rect, self.border_width, self.padding);
        x - self.room().map_or(0.0, |room| rustkit_renderer::text_field_scroll(self.scroll_x, advances, room))
    }

    /// How much of the text shows, px; `None` in a control that does not scroll.
    fn room(&self) -> Option<f32> {
        rustkit_renderer::text_field_clip(self.rect, self.border_width, self.padding, self.kind).map(|clip| clip.width)
    }
}

/// The text control of `list` whose frame is `frame`; not a drop-down.
pub(crate) fn painted_field(list: &rustkit_layout::DisplayList, frame: rustkit_layout::Rect) -> Option<PaintedField<'_>> {
    list.commands.iter().find_map(|c| match c {
        rustkit_layout::DisplayCommand::TextInput {
            rect, value, font_size, text_color, border_width, font_family, font_weight, padding, kind, spacing, scroll_x, ..
        } if *kind != rustkit_layout::TextControlKind::MenuList
            && (rect.x - frame.x).abs() < 0.5
            && (rect.y - frame.y).abs() < 0.5 =>
        {
            Some(PaintedField {
                rect: *rect,
                value,
                font_size: *font_size,
                color: *text_color,
                border_width: *border_width,
                family: font_family,
                weight: *font_weight,
                padding: *padding,
                kind: *kind,
                spacing: *spacing,
                scroll_x: *scroll_x,
            })
        }
        _ => None,
    })
}

impl Engine {
    /// The next relayout brings the focused field's caret into view.
    pub(crate) fn reveal_field_caret(&self, id: EngineViewId, how: Reveal) {
        let Some(raw) = self.focused_text_control(id) else {
            return;
        };
        let lay = &self.views[&id].lay;
        let at = lay.edit_states.borrow().get(&raw).map(|s| selection::char_of_byte(&s.value(), s.focus_position()));
        if let Some(at) = at {
            self.reveal_field_char(id, raw, how, at);
        }
    }

    /// The next relayout brings character boundary `at` of the field `raw` into view.
    pub(crate) fn reveal_field_char(&self, id: EngineViewId, raw: usize, how: Reveal, at: usize) {
        if let Some(view) = self.views.get(&id) {
            let kept = Some(view.lay.field_scroll.get()).filter(|s| s.node == raw).map_or(0.0, |s| s.x);
            view.lay.field_scroll.set(FieldScroll { node: raw, x: kept, reveal: Some((how, at)) });
        }
    }

    /// Before a relayout: the focused field's scroll for its value now. A
    /// field no frame has drawn yet keeps its request for the next one.
    pub(crate) fn settle_field_scroll(&self, id: EngineViewId) {
        let Some(view) = self.views.get(&id) else {
            return;
        };
        let now = view.lay.field_scroll.get();
        if now == FieldScroll::default() {
            return;
        }
        if self.focused_text_control(id) != Some(now.node) {
            view.lay.field_scroll.set(FieldScroll::default());
            return;
        }
        if let Some(x) = self.scrolled_field(id, now) {
            view.lay.field_scroll.set(FieldScroll { x, reveal: None, ..now });
        }
    }

    fn scrolled_field(&self, id: EngineViewId, now: FieldScroll) -> Option<f32> {
        let view = self.views.get(&id)?;
        let control = box_of_node(view.layout.as_ref()?, now.node)?;
        let field = painted_field(view.display_list.as_ref()?, control.dimensions.border_box())?;
        let Some(room) = field.room() else {
            return Some(0.0);
        };
        let mut value = view.lay.edit_states.borrow().get(&now.node)?.value();
        if field.kind == rustkit_layout::TextControlKind::Password {
            value = value.chars().map(|_| rustkit_layout::PASSWORD_MASK).collect();
        }
        let (starts, advances) = field.run(&value);
        let (how, at) = now.reveal.map_or((None, 0), |(how, at)| (Some(how), at));
        let drawn = starts.get(at).copied().unwrap_or(advances.len()).min(advances.len());
        Some(field_scroll(now.x, how, advances[..drawn].iter().sum(), advances.iter().sum(), room))
    }
}

impl layout_ctx::LayoutCtx {
    /// The scroll of the text field `raw` in the view being laid out.
    pub(crate) fn field_scroll_x(&self, raw: usize) -> f32 {
        self.with_building_lay(|lay| lay.field_scroll.get()).filter(|s| s.node == raw).map_or(0.0, |s| s.x)
    }
}
