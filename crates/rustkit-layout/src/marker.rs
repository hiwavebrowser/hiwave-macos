//! css-lists-3 list markers. An outside marker takes no space: it hangs off the start of the list
//! item's border box, on the item's first line, and is only painted. An inside marker is a box at the start of the item's content. The
//! shapes and their places are Blink's (`ListMarker`), measured in Chrome 148
//! (tools/parity_oracle/css_lists_cases.json).

use crate::{
    baseline::{blink_baseline_offset, seat_metrics}, measure_text_advanced, resolve_line_height, BackgroundRepeat, BackgroundSize, BoxType, DisplayCommand,
    DisplayList, FloatContext, LayoutBox, Position, Rect,
};
use rustkit_css::{lists::MarkerSymbol, ComputedStyle, Direction, Display, Float, Length};
use rustkit_text::bidi::{BidiInfo, Direction as TextRunDirection};

/// What a marker draws.
#[derive(Debug, Clone, PartialEq)]
pub enum MarkerKind {
    Symbol(MarkerSymbol),
    Text(String),
    /// `list-style-image`: its url. Drawn at its natural size, once loaded.
    Image(String),
}

/// A list item's outside marker, or on the box of an inside one its shape.
#[derive(Debug, Clone)]
pub struct ListMarker {
    pub kind: MarkerKind,
    /// The `::marker` style where a rule gives one; else the marker has the item's own.
    pub style: Option<Box<ComputedStyle>>,
    /// Written by layout: how far floats from outside the item push the marker in from its edge.
    pub(crate) float_shift: f32,
}

/// Two markers as built; what layout wrote is not compared.
impl PartialEq for ListMarker {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind && self.style == other.style
    }
}

/// Blink's gap between a shape or an image and the item's content.
const SYMBOL_PADDING: f32 = 8.0;
const IMAGE_PADDING: f32 = 7.0;

fn font_px(style: &ComputedStyle) -> f32 {
    match style.font_size {
        Length::Px(px) => px,
        _ => 16.0,
    }
}

/// The primary face's ascent in whole pixels.
fn ascent(style: &ComputedStyle) -> i32 {
    let fs = font_px(style);
    let m = measure_text_advanced("x", &style.font_family, fs, style.font_weight, style.font_style);
    if m.ascent > 0.0 { m.ascent.round() as i32 } else { (fs * 0.8).round() as i32 }
}

/// A shape's box: its x from the marker's start, its y from the font's ascent line, its side.
// Adapted from Blink `core/layout/list/list_marker.cc`, BSD-3-Clause; see THIRD_PARTY_NOTICES.md.
fn symbol_rect(symbol: MarkerSymbol, style: &ComputedStyle) -> (f32, f32, f32) {
    let ascent = ascent(style);
    match symbol {
        MarkerSymbol::DisclosureOpen | MarkerSymbol::DisclosureClosed => {
            let side = font_px(style) * 0.66;
            (0.0, ascent as f32 - side, side)
        }
        _ => {
            let two_thirds = ascent * 2 / 3;
            (1.0, (3 * (ascent - two_thirds) / 2) as f32, ((two_thirds + 1) / 2) as f32)
        }
    }
}

/// How far before the item's content an outside shape starts.
// Adapted from Blink `core/layout/list/list_marker.cc`, BSD-3-Clause; see THIRD_PARTY_NOTICES.md.
fn symbol_outset(symbol: MarkerSymbol, style: &ComputedStyle) -> f32 {
    match symbol {
        MarkerSymbol::DisclosureOpen | MarkerSymbol::DisclosureClosed => {
            symbol_rect(symbol, style).2 + SYMBOL_PADDING
        }
        _ => (ascent(style) * 2 / 3) as f32 + SYMBOL_PADDING,
    }
}

/// `text` in the order it is drawn in a right-to-left item: `1. ` is drawn ` .1`. A text with
/// right-to-left letters is left to the shaper.
fn drawn_right_to_left(text: &str) -> String {
    let bidi = BidiInfo::with_base_direction(text, Some(TextRunDirection::Rtl));
    if BidiInfo::new(text).has_rtl() {
        return text.to_string();
    }
    let mut out = String::new();
    for run in bidi.visual_runs() {
        if run.direction.is_ltr() {
            out.push_str(run.text(text));
            continue;
        }
        out.extend(run.text(text).chars().rev().map(|c| match c {
            '(' => ')',
            ')' => '(',
            '[' => ']',
            ']' => '[',
            '<' => '>',
            '>' => '<',
            '{' => '}',
            '}' => '{',
            c => c,
        }));
    }
    out
}

impl ListMarker {
    pub fn new(kind: MarkerKind, style: Option<Box<ComputedStyle>>) -> Self {
        Self { kind, style, float_shift: 0.0 }
    }

    /// The box of an inside marker of an item with style `item`, the first in its content.
    pub fn into_inside_box(mut self, item: &ComputedStyle) -> LayoutBox {
        let mut style = match self.style.take() {
            Some(own) => *own,
            None => {
                let mut style = ComputedStyle::inherit_from(item);
                style.border_spacing = (0.0, 0.0);
                style
            }
        };
        match self.kind {
            MarkerKind::Text(ref text) => {
                let text = text.clone();
                style.display = Display::Inline;
                style.white_space = rustkit_css::WhiteSpace::Pre;
                // The marker's box keeps its `content`: numbering reads whether it has its own.
                let mut run = style.clone();
                run.content = None;
                run.content_counters = None;
                let run = LayoutBox::new(BoxType::Text(text), run);
                let mut marker = LayoutBox::new(BoxType::Inline, style);
                marker.children.push(run);
                marker
            }
            MarkerKind::Symbol(symbol) => {
                let (_, _, side) = symbol_rect(symbol, &style);
                let (before, width, after) = match symbol {
                    MarkerSymbol::DisclosureOpen | MarkerSymbol::DisclosureClosed => (0.0, side, 0.4),
                    _ => (-1.0, side + 2.0, 1.0),
                };
                style.display = Display::InlineBlock;
                style.margin_left = Length::Px(before);
                style.margin_right = Length::Px(after * font_px(&style));
                style.width = Length::Px(width);
                style.height = Length::Px(ascent(&style) as f32);
                let mut marker = LayoutBox::new(BoxType::Block, style);
                marker.list_marker = Some(Box::new(self));
                marker
            }
            // An inside image would need its natural size here.
            MarkerKind::Image(_) => LayoutBox::new(BoxType::Inline, style),
        }
    }
}

impl LayoutBox {
    /// The baseline of this block's first line, or of the first line in the blocks it starts with.
    fn first_line_baseline(&self) -> Option<f32> {
        for c in &self.children {
            if matches!(c.position, Position::Absolute | Position::Fixed)
                || c.float != Float::None
                || c.style.display == Display::None
            {
                continue;
            }
            match &c.box_type {
                BoxType::Text(text) => {
                    if text.trim().is_empty() && c.dimensions.content.width <= 0.0 {
                        continue;
                    }
                    let fs = font_px(&c.style);
                    let m = measure_text_advanced(text, &c.style.font_family, fs, c.style.font_weight, c.style.font_style);
                    let (ascent, descent) = seat_metrics(&c.style, fs, text, &m);
                    let line = crate::run_line_height(&c.style, fs, &m);
                    return Some(c.dimensions.content.y + blink_baseline_offset(line, ascent, descent));
                }
                BoxType::Image { .. } | BoxType::FormControl(_) => {
                    let hang = if matches!(c.box_type, BoxType::FormControl(_)) && !c.baseline_is_bottom_edge() {
                        c.form_control_baseline_hang()
                    } else {
                        0.0
                    };
                    return Some(c.dimensions.margin_box().bottom() - hang);
                }
                BoxType::LineBreak => return None,
                _ => {
                    if let Some(y) = c.first_line_baseline() {
                        return Some(y);
                    }
                    if c.style.display.is_atomic_inline() {
                        return Some(c.dimensions.margin_box().bottom());
                    }
                }
            }
        }
        None
    }

    /// From the top of a line in this box's own font to its baseline.
    fn own_baseline_offset(&self) -> f32 {
        let fs = font_px(&self.style);
        let m = measure_text_advanced("x", &self.style.font_family, fs, self.style.font_weight, self.style.font_style);
        blink_baseline_offset(self.own_line_height(), m.ascent, m.descent)
    }

    /// The baseline an outside marker of this item stands on.
    fn marker_baseline(&self) -> f32 {
        self.first_line_baseline().unwrap_or_else(|| self.dimensions.content.y + self.own_baseline_offset())
    }

    /// Note how far `floats` push this item's outside marker. They are the floats around the item, not
    /// its own, in the coordinates of `around`, the content box it is in; `None` where it shares none.
    /// The marker moves by what they take of the item's content beside its first line (Chrome 148).
    pub(crate) fn keep_marker_off_floats(&mut self, floats: Option<&FloatContext>, around: Rect) {
        if self.list_marker.is_none() {
            return;
        }
        let shift = floats.filter(|f| !f.is_empty()).map_or(0.0, |floats| {
            let top = self.marker_baseline() - self.own_baseline_offset() - around.y;
            // A line at a float's very edge: not decided by rounding.
            let (left, right) = floats.available_width(top + 0.01, around.width);
            let content = self.dimensions.content;
            if self.style.logical_flow.direction == Direction::Rtl {
                content.right() - (around.x + right)
            } else {
                around.x + left - content.x
            }
        });
        if let Some(marker) = self.list_marker.as_deref_mut() {
            marker.float_shift = shift.max(0.0);
        }
    }

    /// Whether this is a list item whose outside marker makes a line of its own: nothing in it
    /// has one.
    pub(crate) fn marker_needs_a_line(&self) -> bool {
        self.list_marker.is_some()
            && self.style.display == Display::Block
            && self.style.height == Length::Auto
            && self.first_line_baseline().is_none()
    }

    /// The height of a line in this box's own font.
    pub(crate) fn own_line_height(&self) -> f32 {
        resolve_line_height(&self.style, font_px(&self.style))
    }
}

impl DisplayList {
    pub(crate) fn render_list_marker(&mut self, item: &LayoutBox) {
        let Some(marker) = item.list_marker.as_deref() else { return };
        let style: &ComputedStyle = marker.style.as_deref().unwrap_or(&item.style);
        if style.visibility != rustkit_css::Visibility::Visible {
            return;
        }
        let clip = self.overflow_clip(item);
        if let Some((rect, radius)) = clip {
            self.push_clip(rect, radius);
        }
        self.paint_marker(item, marker, style);
        if clip.is_some() {
            self.commands.push(DisplayCommand::PopClip);
        }
    }

    fn paint_marker(&mut self, item: &LayoutBox, marker: &ListMarker, style: &ComputedStyle) {
        let rtl = item.style.logical_flow.direction == Direction::Rtl;
        if item.style.display == Display::InlineBlock && item.node_id.is_none() {
            // The box of an inside shape: as tall as the ascent.
            if let MarkerKind::Symbol(symbol) = marker.kind {
                let content = item.dimensions.content;
                self.render_symbol(symbol, style, content.x, content.y, rtl);
            }
            return;
        }
        let baseline = item.marker_baseline();
        let border = item.dimensions.border_box();
        // The edge the marker hangs off: the item's own, whatever padding or indent its text has.
        let edge = if rtl { border.right() - marker.float_shift } else { border.x + marker.float_shift };
        match &marker.kind {
            MarkerKind::Symbol(symbol) => {
                let top = baseline - ascent(style) as f32;
                let outset = symbol_outset(*symbol, style);
                let (dx, _, side) = symbol_rect(*symbol, style);
                let x = if rtl { edge + outset - 2.0 * dx - side } else { edge - outset };
                self.render_symbol(*symbol, style, x, top, rtl);
            }
            MarkerKind::Text(text) => {
                let drawn = if rtl { drawn_right_to_left(text) } else { text.clone() };
                let text = drawn.as_str();
                let fs = font_px(style);
                let m = crate::measure_text_with_spacing(text, &style.font_family, fs, style.font_weight, style.font_style, 0.0, 0.0);
                let line = crate::run_line_height(style, fs, &m);
                let (ascent, descent) = seat_metrics(style, fs, text, &m);
                let mut run_style = style.clone();
                run_style.letter_spacing = Length::Zero;
                run_style.word_spacing = Length::Zero;
                let mut run = LayoutBox::new(BoxType::Text(text.to_string()), run_style);
                let x = if rtl { edge } else { edge - m.width };
                run.dimensions.content =
                    Rect::new(x, baseline - blink_baseline_offset(line, ascent, descent), m.width, line);
                self.render_text(&run);
            }
            MarkerKind::Image(url) => {
                // In the corner of a wide box next to the item: the painter knows the image's size.
                const ROOM: f32 = 2000.0;
                self.backgrounds.has_resources = true;
                let x = if rtl { edge + IMAGE_PADDING } else { edge - IMAGE_PADDING - ROOM };
                self.commands.push(DisplayCommand::BackgroundImage {
                    url: url.clone(),
                    rect: Rect::new(x, baseline - ROOM, ROOM, ROOM),
                    size: BackgroundSize::Auto,
                    position: (if rtl { 0.0 } else { 1.0 }, 1.0),
                    offset: (0.0, 0.0),
                    repeat: BackgroundRepeat::NoRepeat,
                });
            }
        }
    }

    /// `x`: the marker's start. `rtl`: a closed disclosure triangle points left.
    fn render_symbol(&mut self, symbol: MarkerSymbol, style: &ComputedStyle, x: f32, top: f32, rtl: bool) {
        let (dx, dy, side) = symbol_rect(symbol, style);
        // Blink snaps the shape to whole pixels.
        let disclosure = matches!(symbol, MarkerSymbol::DisclosureOpen | MarkerSymbol::DisclosureClosed);
        let (left, top) = if disclosure { (x + dx, top + dy) } else { ((x + dx).round(), (top + dy).round()) };
        let color = style.color;
        let rect = Rect::new(left, top, side, side);
        let r = side / 2.0;
        self.commands.push(match symbol {
            MarkerSymbol::Disc => DisplayCommand::FillCircle { cx: left + r, cy: top + r, radius: r, color },
            MarkerSymbol::Circle => DisplayCommand::StrokeCircle { cx: left + r, cy: top + r, radius: r, color, width: 1.0 },
            MarkerSymbol::Square => DisplayCommand::SolidColor(color, rect),
            MarkerSymbol::DisclosureClosed | MarkerSymbol::DisclosureOpen => {
                // Adapted from Blink `core/paint/text_fragment_painter.cc`, BSD-3-Clause; see THIRD_PARTY_NOTICES.md.
                let points: [(f32, f32); 3] = if symbol == MarkerSymbol::DisclosureClosed {
                    [(0.0, 0.0), (0.86, 0.5), (0.0, 1.0)].map(|(x, y)| (if rtl { 1.0 - x } else { x }, y))
                } else {
                    [(0.0, 0.07), (0.5, 0.93), (1.0, 0.07)]
                };
                DisplayCommand::FillPolygon {
                    points: points.iter().map(|(px, py)| (left + px * side, top + py * side)).collect(),
                    color,
                }
            }
        });
    }
}
