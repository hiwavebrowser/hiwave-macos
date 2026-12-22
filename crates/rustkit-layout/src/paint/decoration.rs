//! Where a run's underline, overline and line-through go and how thick they
//! are. Chromium 148 draws them on whole pixels, never thinner than one
//! (`tools/parity_oracle/text_decoration_cases.json`).

use super::*;
use crate::measure_text_advanced;
use rustkit_css::{AppliedDecoration, Color, ComputedStyle, TextDecorationLine, TextDecorationStyle};

/// Which of the three lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    Under,
    Over,
    Through,
}

/// The top and thickness of one line of a run whose baseline is at `baseline`,
/// in the font of the box that is decorated: its size and rounded ascent.
fn place(line: Line, baseline: f32, size: f32, ascent: f32, thickness: &Length, offset: &Length) -> (f32, f32) {
    // A percentage is of the font size.
    let px = |l: &Length| l.to_px(size, rustkit_css::root_font_px(), size);
    // `auto` is a tenth of the font size. Its fraction is cut off when drawn
    // but still counts in the gap; an authored thickness is rounded first.
    let (raw, drawn) = match thickness {
        Length::Auto => {
            let raw = (size / 10.0).max(1.0);
            (raw, raw.floor())
        }
        l => {
            let whole = px(l).round().max(1.0);
            (whole, whole)
        }
    };
    let top = match line {
        Line::Under => {
            baseline
                + match offset {
                    Length::Auto => (raw / 2.0).ceil().max(1.0),
                    l => (px(l) + 0.5).floor(),
                }
        }
        Line::Over => baseline - ascent - drawn,
        Line::Through => (baseline - ascent + ascent * 2.0 / 3.0 - raw / 2.0 + 0.5).floor(),
    };
    (top, drawn)
}

fn lines(line: TextDecorationLine) -> impl Iterator<Item = Line> {
    [(line.underline, Line::Under), (line.overline, Line::Over), (line.line_through, Line::Through)]
        .into_iter()
        .filter_map(|(on, line)| on.then_some(line))
}

impl DisplayList {
    /// The lines of a run and of the ancestors whose decorations reach it, the
    /// outermost first, over `width` from `x`.
    pub(super) fn text_decorations(&mut self, style: &ComputedStyle, size: f32, x: f32, width: f32, baseline: f32, color: Color) {
        let own = (style.text_decoration_line != TextDecorationLine::NONE).then(|| AppliedDecoration {
            line: style.text_decoration_line,
            style: style.text_decoration_style,
            color,
            thickness: style.text_decoration_thickness.clone(),
            underline_offset: style.text_underline_offset.clone(),
            font_size: size,
            font_family: style.font_family.clone(),
            font_weight: style.font_weight,
            font_style: style.font_style,
        });
        let handed_down = style.ancestor_decorations.clone();
        for d in handed_down.iter().flat_map(|all| all.iter()).chain(own.as_ref()) {
            if d.color.a <= 0.0 || width <= 0.0 {
                continue;
            }
            // Only the lines above the baseline ask how tall the font is.
            let ascent = if d.line.overline || d.line.line_through {
                measure_text_advanced("x", &d.font_family, d.font_size, d.font_weight, d.font_style).ascent.round()
            } else {
                0.0
            };
            for line in lines(d.line) {
                let (y, thickness) = place(line, baseline, d.font_size, ascent, &d.thickness, &d.underline_offset);
                self.commands.push(DisplayCommand::TextDecoration {
                    x,
                    y,
                    width,
                    thickness,
                    color: d.color,
                    style: match d.style {
                        TextDecorationStyle::Solid => TextDecorationStyleValue::Solid,
                        TextDecorationStyle::Double => TextDecorationStyleValue::Double,
                        TextDecorationStyle::Dotted => TextDecorationStyleValue::Dotted,
                        TextDecorationStyle::Dashed => TextDecorationStyleValue::Dashed,
                        TextDecorationStyle::Wavy => TextDecorationStyleValue::Wavy,
                    },
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ascent and descent of an em, and whether macOS makes it 15% taller.
    type Face = (f32, f32, bool);
    const ARIAL: Face = (0.905273, 0.211914, false);
    const GEORGIA: Face = (0.916992, 0.219238, false);
    const HELVETICA: Face = (0.770020, 0.229980, true);
    const TIMES: Face = (0.75, 0.25, true);

    /// Face, size, line, thickness and offset; then the first row Chromium
    /// 148 inks in a 60px line, and how many. From text_decoration_cases.json.
    #[rustfmt::skip]
    const CHROMIUM: &[(Face, f32, &str, &str, &str, i32, i32)] = &[
        (HELVETICA, 9.0, "underline", "auto", "auto", 34, 1),
        (HELVETICA, 11.0, "underline", "auto", "auto", 34, 1),
        (HELVETICA, 12.0, "underline", "auto", "auto", 35, 1),
        (HELVETICA, 13.0, "underline", "auto", "auto", 35, 1),
        (HELVETICA, 14.0, "underline", "auto", "auto", 36, 1),
        (HELVETICA, 16.0, "underline", "auto", "auto", 36, 1),
        (HELVETICA, 18.0, "underline", "auto", "auto", 37, 1),
        (HELVETICA, 20.0, "underline", "auto", "auto", 37, 2),
        (HELVETICA, 24.0, "underline", "auto", "auto", 40, 2),
        (HELVETICA, 32.0, "underline", "auto", "auto", 43, 3),
        (HELVETICA, 48.0, "underline", "auto", "auto", 49, 4),
        (ARIAL, 9.0, "underline", "auto", "auto", 34, 1),
        (ARIAL, 11.0, "underline", "auto", "auto", 35, 1),
        (ARIAL, 12.0, "underline", "auto", "auto", 35, 1),
        (ARIAL, 13.0, "underline", "auto", "auto", 35, 1),
        (ARIAL, 14.0, "underline", "auto", "auto", 36, 1),
        (ARIAL, 16.0, "underline", "auto", "auto", 36, 1),
        (ARIAL, 18.0, "underline", "auto", "auto", 37, 1),
        (ARIAL, 20.0, "underline", "auto", "auto", 38, 2),
        (ARIAL, 24.0, "underline", "auto", "auto", 40, 2),
        (ARIAL, 32.0, "underline", "auto", "auto", 43, 3),
        (ARIAL, 48.0, "underline", "auto", "auto", 49, 4),
        (TIMES, 9.0, "underline", "auto", "auto", 34, 1),
        (TIMES, 11.0, "underline", "auto", "auto", 34, 1),
        (TIMES, 12.0, "underline", "auto", "auto", 35, 1),
        (TIMES, 13.0, "underline", "auto", "auto", 35, 1),
        (TIMES, 14.0, "underline", "auto", "auto", 35, 1),
        (TIMES, 16.0, "underline", "auto", "auto", 36, 1),
        (TIMES, 18.0, "underline", "auto", "auto", 37, 1),
        (TIMES, 20.0, "underline", "auto", "auto", 37, 2),
        (TIMES, 24.0, "underline", "auto", "auto", 40, 2),
        (TIMES, 32.0, "underline", "auto", "auto", 42, 3),
        (TIMES, 48.0, "underline", "auto", "auto", 48, 4),
        (GEORGIA, 9.0, "underline", "auto", "auto", 34, 1),
        (GEORGIA, 11.0, "underline", "auto", "auto", 35, 1),
        (GEORGIA, 12.0, "underline", "auto", "auto", 35, 1),
        (GEORGIA, 13.0, "underline", "auto", "auto", 35, 1),
        (GEORGIA, 14.0, "underline", "auto", "auto", 36, 1),
        (GEORGIA, 16.0, "underline", "auto", "auto", 36, 1),
        (GEORGIA, 18.0, "underline", "auto", "auto", 37, 1),
        (GEORGIA, 20.0, "underline", "auto", "auto", 38, 2),
        (GEORGIA, 24.0, "underline", "auto", "auto", 40, 2),
        (GEORGIA, 32.0, "underline", "auto", "auto", 43, 3),
        (GEORGIA, 48.0, "underline", "auto", "auto", 49, 4),
        (ARIAL, 11.0, "overline", "auto", "auto", 23, 1),
        (ARIAL, 11.0, "line-through", "auto", "auto", 30, 1),
        (ARIAL, 12.0, "overline", "auto", "auto", 22, 1),
        (ARIAL, 12.0, "line-through", "auto", "auto", 30, 1),
        (ARIAL, 16.0, "overline", "auto", "auto", 20, 1),
        (ARIAL, 16.0, "line-through", "auto", "auto", 30, 1),
        (ARIAL, 24.0, "overline", "auto", "auto", 14, 2),
        (ARIAL, 24.0, "line-through", "auto", "auto", 29, 2),
        (ARIAL, 32.0, "overline", "auto", "auto", 9, 3),
        (ARIAL, 32.0, "line-through", "auto", "auto", 30, 3),
        (ARIAL, 48.0, "overline", "auto", "auto", 0, 3),
        (ARIAL, 48.0, "line-through", "auto", "auto", 29, 4),
        (ARIAL, 16.0, "underline", "1px", "auto", 36, 1),
        (ARIAL, 16.0, "line-through", "1px", "auto", 30, 1),
        (ARIAL, 16.0, "underline", "2px", "auto", 36, 2),
        (ARIAL, 16.0, "line-through", "2px", "auto", 29, 2),
        (ARIAL, 16.0, "underline", "3px", "auto", 37, 3),
        (ARIAL, 16.0, "line-through", "3px", "auto", 29, 3),
        (ARIAL, 16.0, "underline", "0.5px", "auto", 36, 1),
        (ARIAL, 16.0, "line-through", "0.5px", "auto", 30, 1),
        (ARIAL, 16.0, "underline", "2.5px", "auto", 37, 3),
        (ARIAL, 16.0, "line-through", "2.5px", "auto", 29, 3),
        (ARIAL, 16.0, "underline", "5px", "auto", 38, 5),
        (ARIAL, 16.0, "line-through", "5px", "auto", 28, 5),
        (ARIAL, 16.0, "underline", ".1em", "auto", 36, 2),
        (ARIAL, 16.0, "line-through", ".1em", "auto", 29, 2),
        (ARIAL, 16.0, "underline", "10%", "auto", 36, 2),
        (ARIAL, 16.0, "line-through", "10%", "auto", 29, 2),
        (ARIAL, 16.0, "underline", "auto", "auto", 36, 1),
        (ARIAL, 16.0, "line-through", "auto", "auto", 30, 1),
        (ARIAL, 16.0, "underline", "3px", "auto", 37, 3),
        (ARIAL, 16.0, "underline", "auto", "3px", 38, 1),
        (ARIAL, 16.0, "underline", "auto", "0", 35, 1),
        (ARIAL, 16.0, "underline", "auto", ".2em", 38, 1),
        (ARIAL, 16.0, "underline", "auto", "25%", 39, 1),
    ];

    #[test]
    fn solid_lines_are_where_chromium_draws_them() {
        let mut wrong = Vec::new();
        for &((up, down, taller), size, line, thickness, offset, top, rows) in CHROMIUM {
            let (mut ascent, descent) = ((up * size).round(), (down * size).round());
            if taller {
                ascent += ((ascent + descent) * 0.15 + 0.5).floor();
            }
            let baseline = ((60.0 - ascent - descent) / 2.0).floor() + ascent;
            let length = |v: &str| rustkit_css::parse_length(v).expect("a length");
            let which = match line {
                "underline" => Line::Under,
                "overline" => Line::Over,
                _ => Line::Through,
            };
            let (y, thick) = place(which, baseline, size, ascent, &length(thickness), &length(offset));
            // What is above the page is not in the picture.
            let (first, last) = (y.max(0.0) as i32, (y + thick) as i32);
            if (first, last - first) != (top, rows) {
                wrong.push(format!("{size}px {line} {thickness} {offset}: chrome {top}+{rows}, ours {first}+{}", last - first));
            }
        }
        assert!(wrong.is_empty(), "{} of {} wrong:\n{}", wrong.len(), CHROMIUM.len(), wrong.join("\n"));
    }
}
