//! Drawing commands in device px (`rustkit_css::device_scale`). Layout and paint build a list in CSS
//! px; the renderer draws a scaled copy of what is visible, so glyphs are rasterised at the size they
//! are shown at. What the renderer sizes from a bitmap's own px, or draws at a fixed size, it scales
//! itself (`Renderer::set_scale`).

use super::{BackgroundSize, DisplayCommand, PathPaint};
use crate::{FilterStep, Rect};
use rustkit_css::{ColorStop, Gradient, RadialSize, StickyRule, StopPosition};
use std::sync::Arc;

pub fn scale_commands(commands: &[DisplayCommand], zoom: f32) -> Vec<DisplayCommand> {
    commands.iter().map(|command| scale_command(command, zoom)).collect()
}

pub fn scale_command(command: &DisplayCommand, zoom: f32) -> DisplayCommand {
    let mut command = command.clone();
    scale(&mut command, zoom);
    command
}

fn px(z: f32, values: &mut [&mut f32]) {
    for v in values {
        **v *= z;
    }
}

fn rect(z: f32, r: &mut Rect) {
    px(z, &mut [&mut r.x, &mut r.y, &mut r.width, &mut r.height]);
}

fn pair(z: f32, p: &mut (f32, f32)) {
    px(z, &mut [&mut p.0, &mut p.1]);
}

fn size(z: f32, s: &mut BackgroundSize) {
    if let BackgroundSize::Explicit { width, height } = s {
        for v in [width, height].into_iter().flatten() {
            *v *= z;
        }
    }
}

fn stops(z: f32, stops: &mut [ColorStop]) {
    for stop in stops {
        if let Some(StopPosition::Pixels(p)) = &mut stop.position {
            *p *= z;
        }
    }
}

fn radial(z: f32, s: &mut RadialSize) {
    if let RadialSize::Explicit(rx, ry) = s {
        px(z, &mut [rx, ry]);
    }
}

fn sticky(z: f32, rule: &mut StickyRule) {
    let StickyRule { port: _, scrollport, natural, top, right, bottom, left, room_x, room_y } = rule;
    for r in [scrollport, natural] {
        px(z, &mut [&mut r.0, &mut r.1, &mut r.2, &mut r.3]);
    }
    for v in [top, right, bottom, left].into_iter().flatten() {
        *v *= z;
    }
    pair(z, room_x);
    pair(z, room_y);
}

/// No wildcard arm: a new command says here which of its fields are lengths.
fn scale(command: &mut DisplayCommand, z: f32) {
    use DisplayCommand as C;
    match command {
        C::SolidColor(_, r) | C::FillRect { rect: r, .. } | C::FillEllipse { rect: r, .. } | C::PushClip(r) => rect(z, r),
        C::RoundedRect { rect: r, radius, .. } | C::PushClipRounded { rect: r, radius } => {
            rect(z, r);
            *radius = radius.scaled(z, z);
        }
        C::Border { color: _, rect: r, top, right, bottom, left } => {
            rect(z, r);
            px(z, &mut [top, right, bottom, left]);
        }
        C::Text { x, y, font_size, advances, ascent, run, .. } => {
            px(z, &mut [x, y, font_size]);
            advances.iter_mut().flatten().chain(ascent).for_each(|v| *v *= z);
            if let Some(run) = run {
                // Not `shaped_size`: the run's face is found by it.
                let run = Arc::make_mut(run);
                px(z, &mut [&mut run.font_size, &mut run.ascent, &mut run.descent, &mut run.leading]);
                for g in &mut run.glyphs {
                    px(z, &mut [&mut g.advance, &mut g.x_offset, &mut g.y_offset]);
                }
            }
        }
        C::GradientText { x, y, font_size, gradient, rect: r, advances, ascent, .. } => {
            px(z, &mut [x, y, font_size]);
            rect(z, r);
            advances.iter_mut().flatten().chain(ascent).for_each(|v| *v *= z);
            match gradient {
                Gradient::Linear(g) => stops(z, &mut g.stops),
                Gradient::Radial(g) => {
                    stops(z, &mut g.stops);
                    radial(z, &mut g.size);
                }
                Gradient::Conic(_) => {}
            }
        }
        C::TextDecoration { x, y, width, thickness, .. } => px(z, &mut [x, y, width, thickness]),
        C::Image { src_rect: _, dest_rect, content_box, object_position_offset, .. } => {
            rect(z, dest_rect);
            rect(z, content_box);
            pair(z, object_position_offset);
        }
        C::BackgroundImage { rect: r, size: s, offset, .. } | C::MaskedColor { rect: r, size: s, offset, .. } => {
            rect(z, r);
            size(z, s);
            pair(z, offset);
        }
        C::BoxShadow { offset_x, offset_y, blur_radius, spread_radius, rect: r, border_radius, .. } => {
            px(z, &mut [offset_x, offset_y, blur_radius, spread_radius]);
            rect(z, r);
            *border_radius = border_radius.scaled(z, z);
        }
        C::BackdropFilter { rect: r, border_radius, steps, own_groups: _ } => {
            rect(z, r);
            *border_radius = border_radius.scaled(z, z);
            for step in steps {
                match step {
                    FilterStep::Blur(sigma) => *sigma *= z,
                    FilterStep::ColorMatrix(_) => {}
                }
            }
        }
        C::LinearGradient { rect: r, stops: s, border_radius, .. } => {
            rect(z, r);
            stops(z, s);
            *border_radius = border_radius.scaled(z, z);
        }
        C::RadialGradient { rect: r, size, stops: s, border_radius, .. } => {
            rect(z, r);
            radial(z, size);
            stops(z, s);
            *border_radius = border_radius.scaled(z, z);
        }
        // Its stops are angles and its centre a fraction.
        C::ConicGradient { rect: r, border_radius, .. } => {
            rect(z, r);
            *border_radius = border_radius.scaled(z, z);
        }
        C::TextInput { rect: r, font_size, border_width, padding, spacing, .. } => {
            rect(z, r);
            px(z, &mut [font_size, border_width, &mut spacing.letter_spacing, &mut spacing.word_spacing]);
            padding.iter_mut().for_each(|p| *p *= z);
        }
        C::ListBox { rect: r, row_height, font_size, border_width, .. } => {
            rect(z, r);
            px(z, &mut [row_height, font_size, border_width]);
        }
        C::Button { rect: r, font_size, border_width, border_radius, padding, .. } => {
            rect(z, r);
            px(z, &mut [font_size, border_width, border_radius]);
            padding.iter_mut().for_each(|p| *p *= z);
        }
        C::FocusRing { rect: r, width, offset, .. } => {
            rect(z, r);
            px(z, &mut [width, offset]);
        }
        C::Caret { x, y, height, .. } => px(z, &mut [x, y, height]),
        C::PushClipPath { rect: r, contours, .. } => {
            rect(z, r);
            contours.iter_mut().flatten().for_each(|p| pair(z, p));
        }
        C::RoundedBorder { rect: r, widths, radius, .. } => {
            rect(z, r);
            widths.iter_mut().for_each(|w| *w *= z);
            *radius = radius.scaled(z, z);
        }
        C::PushStackingContext { rect: r, .. } => rect(z, r),
        C::PushTransform { matrix, origin } => {
            px(z, &mut matrix[4..].iter_mut().collect::<Vec<_>>());
            pair(z, origin);
        }
        C::PushWindowSticky(rule) => sticky(z, rule),
        C::StrokeRect { rect: r, width, .. } => {
            rect(z, r);
            *width *= z;
        }
        C::FillCircle { cx, cy, radius, .. } => px(z, &mut [cx, cy, radius]),
        C::StrokeCircle { cx, cy, radius, width, .. } => px(z, &mut [cx, cy, radius, width]),
        C::Line { x1, y1, x2, y2, width, .. } => px(z, &mut [x1, y1, x2, y2, width]),
        C::Polyline { points, width, .. } | C::StrokePolygon { points, width, .. } => {
            points.iter_mut().for_each(|p| pair(z, p));
            *width *= z;
        }
        C::FillPolygon { points, .. } | C::GradientPolygon { points, .. } => points.iter_mut().for_each(|p| pair(z, p)),
        C::FillPath { shape, paint } => {
            *shape = Arc::new(shape.scaled(z));
            match paint {
                PathPaint::Color(_) => {}
                // `along` is a direction.
                PathPaint::Bands { along: _, bands } => {
                    bands.iter_mut().flat_map(|(points, _)| points).for_each(|p| pair(z, p));
                }
            }
        }
        C::FillQuads { quads, .. } => {
            *quads = quads.iter().map(|q| q.map(|(x, y)| (x * z, y * z))).collect();
        }
        C::PopClip
        | C::PopStackingContext
        | C::PopTransform
        | C::PushOpacity(_)
        | C::PopOpacity
        | C::PushFilter(_)
        | C::PopFilter
        | C::PushViewportFixed
        | C::PopViewportFixed
        | C::PopWindowSticky => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BorderRadius;
    use rustkit_css::Color;

    #[test]
    fn lengths_scale_and_ratios_do_not() {
        let list = [
            DisplayCommand::RoundedRect {
                color: Color::BLACK,
                rect: Rect::new(10.0, 20.0, 30.0, 40.0),
                radius: BorderRadius::uniform(4.0),
            },
            DisplayCommand::PushTransform { matrix: [2.0, 0.0, 0.0, 2.0, 5.0, 6.0], origin: (7.0, 8.0) },
            DisplayCommand::BackgroundImage {
                url: "u".into(),
                rect: Rect::new(0.0, 0.0, 10.0, 10.0),
                size: BackgroundSize::Explicit { width: Some(8.0), height: None },
                position: (0.5, 0.5),
                offset: (-3.0, 1.0),
                repeat: Default::default(),
            },
        ];
        let out = scale_commands(&list, 2.0);
        assert_eq!(
            out,
            [
                DisplayCommand::RoundedRect {
                    color: Color::BLACK,
                    rect: Rect::new(20.0, 40.0, 60.0, 80.0),
                    radius: BorderRadius::uniform(8.0),
                },
                DisplayCommand::PushTransform { matrix: [2.0, 0.0, 0.0, 2.0, 10.0, 12.0], origin: (14.0, 16.0) },
                DisplayCommand::BackgroundImage {
                    url: "u".into(),
                    rect: Rect::new(0.0, 0.0, 20.0, 20.0),
                    size: BackgroundSize::Explicit { width: Some(16.0), height: None },
                    position: (0.5, 0.5),
                    offset: (-6.0, 2.0),
                    repeat: Default::default(),
                },
            ]
        );
        assert_eq!(scale_commands(&out, 0.5), list);
    }
}
