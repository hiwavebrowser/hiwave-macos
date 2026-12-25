//! css-lists-3 list markers. An outside marker takes no space: it hangs off the list item's first
//! line and is only painted. An inside marker is a box at the start of the item's content. The
//! shapes and their places are Blink's (`ListMarker`), measured in Chrome 148
//! (tools/parity_oracle/css_lists_cases.json).

use crate::{
    baseline::{blink_baseline_offset, seat_metrics}, measure_text_advanced, resolve_line_height, BackgroundRepeat, BackgroundSize, BoxType, DisplayCommand,
    DisplayList, LayoutBox, Position, Rect,
};
use rustkit_css::{lists::MarkerSymbol, ComputedStyle, Display, Float, Length};

/// What a marker draws.
#[derive(Debug, Clone, PartialEq)]
pub enum MarkerKind {
    Symbol(MarkerSymbol),
    Text(String),
    /// `list-style-image`: its url. Drawn at its natural size, once loaded.
    Image(String),
}

/// A list item's outside marker, or on the box of an inside one its shape.
#[derive(Debug, Clone, PartialEq)]
pub struct ListMarker {
    pub kind: MarkerKind,
    /// The `::marker` style where a rule gives one; else the marker has the item's own.
    pub style: Option<Box<ComputedStyle>>,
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
fn symbol_outset(symbol: MarkerSymbol, style: &ComputedStyle) -> f32 {
    match symbol {
        MarkerSymbol::DisclosureOpen | MarkerSymbol::DisclosureClosed => {
            symbol_rect(symbol, style).2 + SYMBOL_PADDING
        }
        _ => (ascent(style) * 2 / 3) as f32 + SYMBOL_PADDING,
    }
}

impl ListMarker {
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
    /// The left edge and the baseline of this block's first line, or of the first line in the
    /// blocks it starts with.
    fn first_line_start(&self) -> Option<(f32, f32)> {
        for c in &self.children {
            if matches!(c.position, Position::Absolute | Position::Fixed)
                || c.float != Float::None
                || c.style.display == Display::None
            {
                continue;
            }
            let border = c.dimensions.border_box();
            match &c.box_type {
                BoxType::Text(text) => {
                    if text.trim().is_empty() && c.dimensions.content.width <= 0.0 {
                        continue;
                    }
                    let fs = font_px(&c.style);
                    let m = measure_text_advanced(text, &c.style.font_family, fs, c.style.font_weight, c.style.font_style);
                    let (ascent, descent) = seat_metrics(&c.style, fs, text, &m);
                    let line = crate::run_line_height(&c.style, fs, &m);
                    let x = c
                        .text_lines
                        .as_ref()
                        .and_then(|l| l.first())
                        .map_or(c.dimensions.content.x, |l| {
                            l.fragment_rect(0, c.dimensions.content.x, c.dimensions.content.y, line, line).x
                        });
                    return Some((x, c.dimensions.content.y + blink_baseline_offset(line, ascent, descent)));
                }
                BoxType::Image { .. } | BoxType::FormControl(_) => {
                    let hang = if matches!(c.box_type, BoxType::FormControl(_)) && !c.baseline_is_bottom_edge() {
                        c.form_control_baseline_hang()
                    } else {
                        0.0
                    };
                    let margin = c.dimensions.margin_box();
                    return Some((margin.x, margin.y + margin.height - hang));
                }
                BoxType::LineBreak => return None,
                _ => {
                    if let Some((x, y)) = c.first_line_start() {
                        let inline = c.style.display.is_inline_level();
                        return Some((if inline { border.x - c.dimensions.margin.left } else { x }, y));
                    }
                    if c.style.display.is_atomic_inline() {
                        let margin = c.dimensions.margin_box();
                        return Some((margin.x, margin.y + margin.height));
                    }
                }
            }
        }
        None
    }

    /// Whether this is a list item whose outside marker makes a line of its own: nothing in it
    /// has one.
    pub(crate) fn marker_needs_a_line(&self) -> bool {
        self.list_marker.is_some()
            && self.style.display == Display::Block
            && self.style.height == Length::Auto
            && self.first_line_start().is_none()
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
        self.paint_marker(item, &marker.kind, style);
        if clip.is_some() {
            self.commands.push(DisplayCommand::PopClip);
        }
    }

    fn paint_marker(&mut self, item: &LayoutBox, kind: &MarkerKind, style: &ComputedStyle) {
        let content = item.dimensions.content;
        if item.style.display == Display::InlineBlock && item.node_id.is_none() {
            // The box of an inside shape: as tall as the ascent.
            if let MarkerKind::Symbol(symbol) = *kind {
                self.render_symbol(symbol, style, content.x, content.y);
            }
            return;
        }
        let (x, baseline) = item.first_line_start().unwrap_or_else(|| {
            let fs = font_px(&item.style);
            let m = measure_text_advanced("x", &item.style.font_family, fs, item.style.font_weight, item.style.font_style);
            (content.x, content.y + blink_baseline_offset(item.own_line_height(), m.ascent, m.descent))
        });
        match kind {
            MarkerKind::Symbol(symbol) => {
                let top = baseline - ascent(style) as f32;
                self.render_symbol(*symbol, style, x - symbol_outset(*symbol, style), top);
            }
            MarkerKind::Text(text) => {
                let fs = font_px(style);
                let m = crate::measure_text_with_spacing(text, &style.font_family, fs, style.font_weight, style.font_style, 0.0, 0.0);
                let line = crate::run_line_height(style, fs, &m);
                let (ascent, descent) = seat_metrics(style, fs, text, &m);
                let mut run_style = style.clone();
                run_style.letter_spacing = Length::Zero;
                run_style.word_spacing = Length::Zero;
                let mut run = LayoutBox::new(BoxType::Text(text.clone()), run_style);
                run.dimensions.content =
                    Rect::new(x - m.width, baseline - blink_baseline_offset(line, ascent, descent), m.width, line);
                self.render_text(&run);
            }
            MarkerKind::Image(url) => {
                // Bottom right of a wide box: the painter knows the image's size.
                const ROOM: f32 = 2000.0;
                self.backgrounds.has_resources = true;
                self.commands.push(DisplayCommand::BackgroundImage {
                    url: url.clone(),
                    rect: Rect::new(x - IMAGE_PADDING - ROOM, baseline - ROOM, ROOM, ROOM),
                    size: BackgroundSize::Auto,
                    position: (1.0, 1.0),
                    offset: (0.0, 0.0),
                    repeat: BackgroundRepeat::NoRepeat,
                });
            }
        }
    }

    fn render_symbol(&mut self, symbol: MarkerSymbol, style: &ComputedStyle, x: f32, top: f32) {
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
                let points: [(f32, f32); 3] = if symbol == MarkerSymbol::DisclosureClosed {
                    [(0.0, 0.0), (0.86, 0.5), (0.0, 1.0)]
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
