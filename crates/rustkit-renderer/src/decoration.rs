//! The patterns of a text decoration line, as the pixels Chromium 148 inks
//! (`tools/parity_oracle/text_decoration_cases.json`).

use rustkit_layout::{Rect, TextDecorationStyleValue as Style};

/// Past this a pattern is drawn as a plain line: it is one quad per dash or
/// pixel, and no page reads the pattern of a line this long.
const LONGEST_PATTERN: f32 = 20_000.0;

/// The line from (`x`, `y`) as rectangles and how covered each is (0 to 1).
pub(crate) fn pieces(x: f32, y: f32, width: f32, thickness: f32, style: Style, mut emit: impl FnMut(Rect, f32)) {
    let t = thickness;
    if width > LONGEST_PATTERN && !matches!(style, Style::Double) {
        return emit(Rect::new(x, y, width, t), 1.0);
    }
    match style {
        Style::Solid => emit(Rect::new(x, y, width, t), 1.0),
        Style::Double => {
            emit(Rect::new(x, y, width, t), 1.0);
            emit(Rect::new(x, y + t + 1.0, width, t), 1.0);
        }
        Style::Dotted | Style::Dashed => {
            let (left, length) = (x.round(), width.floor());
            if style == Style::Dotted && t >= 3.0 {
                let pitch = t + dash_gap(length, t, t) - 0.01;
                let mut at = 0.0;
                while at + t <= length + 0.5 {
                    dot(left + at, y, t, &mut emit);
                    at += pitch;
                }
                return;
            }
            let (dash, gap) = match style {
                Style::Dotted => (t, t),
                _ if t >= 3.0 => (2.0 * t, dash_gap(length, 2.0 * t, t)),
                _ => (3.0 * t, dash_gap(length, 3.0 * t, 2.0 * t)),
            };
            let mut at = 0.0;
            while at < length {
                span(left + at, left + (at + dash).min(length), y, t, &mut emit);
                at += dash + gap;
            }
        }
        Style::Wavy => {
            let (left, length) = (x.round(), width.floor() as usize);
            let wave = wave(t);
            for column in 0..length {
                for &(row, cover) in &wave[column % wave.len()] {
                    emit(Rect::new(left + column as f32, y + row as f32, 1.0, 1.0), cover);
                }
            }
        }
    }
}

/// The gap nearest `gap` with which whole dashes fill `length`, one at each end.
fn dash_gap(length: f32, dash: f32, gap: f32) -> f32 {
    let fewer = ((length + gap) / (dash + gap)).floor();
    let with = |n: f32| (length - n * dash) / (n - 1.0);
    let (wide, narrow) = (with(fewer), with(fewer + 1.0));
    if fewer <= 1.0 {
        gap
    } else if narrow <= 0.0 || (wide - gap).abs() < (narrow - gap).abs() {
        wide
    } else {
        narrow
    }
}

/// A dash from `from` to `to`, its ends as covered as they reach into a pixel.
fn span(from: f32, to: f32, y: f32, t: f32, emit: &mut impl FnMut(Rect, f32)) {
    let (first, last) = (from.ceil(), to.floor());
    if first > last {
        return emit(Rect::new(last, y, 1.0, t), to - from);
    }
    if from < first {
        emit(Rect::new(first - 1.0, y, 1.0, t), first - from);
    }
    if first < last {
        emit(Rect::new(first, y, last - first, t), 1.0);
    }
    if last < to {
        emit(Rect::new(last, y, 1.0, t), to - last);
    }
}

/// How much of the pixel at (`x`, `y`) is `inside`, from sixteen points.
fn covered(x: f32, y: f32, inside: impl Fn(f32, f32) -> bool) -> f32 {
    let at = |i: u32| 0.125 + 0.25 * i as f32;
    (0..16).filter(|i| inside(x + at(i % 4), y + at(i / 4))).count() as f32 / 16.0
}

fn dot(left: f32, y: f32, t: f32, emit: &mut impl FnMut(Rect, f32)) {
    let r = t / 2.0;
    let first = left.floor();
    for row in 0..t.ceil() as i32 {
        for column in 0..=t.ceil() as i32 {
            let (px, py) = (first + column as f32, row as f32);
            let cover = covered(px, py, |sx, sy| (sx - left - r).powi(2) + (sy - r).powi(2) <= r * r);
            if cover > 0.0 {
                emit(Rect::new(px, y + py, 1.0, 1.0), cover);
            }
        }
    }
}

/// One period of the wave, by column: the rows from the line's top and how
/// covered each is. The curve is an S from the axis down, up and back, drawn as
/// thick as the line; its sizes fit Chromium's pixels at 1, 2 and 4px.
fn wave(t: f32) -> Vec<Vec<(i32, f32)>> {
    let (period, reach, axis) = (4.0 * t + 3.0, 3.0 * t + 1.0, t + 1.5);
    let curve: Vec<(f32, f32)> = (-1..=1)
        .flat_map(|k| {
            (0..64).map(move |i| {
                let s = i as f32 / 64.0;
                let u = 1.0 - s;
                let middle = 3.0 * u * u * s + 3.0 * u * s * s;
                (period * (k as f32 + middle * 0.5 + s * s * s), axis + 3.0 * reach * u * s * (u - s))
            })
        })
        .collect();
    let (top, bottom) = ((axis - reach * 0.3 - t).floor() as i32, (axis + reach * 0.3 + t).ceil() as i32);
    (0..period.round().max(1.0) as i32)
        .map(|column| {
            let near: Vec<_> = curve.iter().filter(|p| (p.0 - column as f32).abs() <= t + 2.0).collect();
            (top..bottom)
                .filter_map(|row| {
                    let cover = covered(column as f32, row as f32, |x, y| {
                        near.iter().any(|p| (p.0 - x).powi(2) + (p.1 - y).powi(2) <= t * t / 4.0)
                    });
                    (cover > 0.0).then_some((row, cover))
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ink down one column and along the strongest row, for the 16px Arial
    /// run Chromium was measured on: 204.66px wide, its baseline at 35.
    #[test]
    fn patterns_ink_what_chromium_inks() {
        let doc: serde_json::Value =
            serde_json::from_str(include_str!("../../../tools/parity_oracle/text_decoration_cases.json")).expect("cases");
        let mut wrong = Vec::new();
        let mut checked = 0;
        for case in doc["cases"].as_array().expect("cases") {
            let name = case["name"].as_str().expect("name");
            let Some((word, size)) = name.split_once(' ') else { continue };
            let style = match word {
                "dotted" => Style::Dotted,
                "dashed" => Style::Dashed,
                "double" => Style::Double,
                "wavy" => Style::Wavy,
                _ => continue,
            };
            let t: f32 = size.trim_end_matches("px").parse().expect("thickness");
            let mut ink = vec![[0.0f32; 60]; 210];
            pieces(0.0, 35.0 + (t / 2.0).ceil(), 204.66, t, style, |r, cover| {
                for x in r.x as usize..((r.x + r.width).ceil() as usize).min(210) {
                    for y in r.y as usize..(r.y + r.height).ceil() as usize {
                        ink[x][y] += 255.0 * cover;
                    }
                }
            });
            let down = |x: usize| (0..60).map(|y| ink[x][y]).collect::<Vec<_>>();
            let best = (0..60)
                .max_by(|a, b| (0..48).map(|x| ink[x][*a]).sum::<f32>().total_cmp(&(0..48).map(|x| ink[x][*b]).sum::<f32>()).then(b.cmp(a)))
                .expect("a row");
            let mut rows = vec![0.0f32; 60];
            for row in case["chrome"]["rows"].as_array().expect("rows") {
                rows[row[0].as_u64().expect("y") as usize] = row[1].as_f64().expect("ink") as f32;
            }
            let across: Vec<f32> = case["chrome"]["across"].as_array().expect("across").iter().map(|v| v.as_f64().expect("ink") as f32).collect();
            let ours: Vec<f32> = (0..48).map(|x| ink[x][best]).collect();
            // One pixel's answer is one of a few levels of coverage.
            let off = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            let mean = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<f32>() / a.len() as f32;
            checked += 1;
            if off(&ours, &across) > 130.0 || mean(&ours, &across) > 20.0 || off(&down(20), &rows) > 130.0 {
                wrong.push(format!("{name}\n  across {across:?}\n  ours   {ours:?}\n  rows {rows:?}\n  ours {:?}", down(20)));
            }
        }
        assert_eq!(checked, 12);
        assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    }

    #[test]
    fn a_short_line_still_draws() {
        for style in [Style::Solid, Style::Double, Style::Dotted, Style::Dashed, Style::Wavy] {
            for width in [1.0, 2.5, 5.0, 9.0] {
                let mut ink = 0.0;
                pieces(3.4, 7.0, width, 1.0, style, |r, cover| {
                    assert!(cover > 0.0 && cover <= 1.0 && r.width > 0.0, "{style:?} {width}: {r:?} {cover}");
                    ink += r.width * r.height * cover;
                });
                assert!(ink > 0.0, "{style:?} {width}");
            }
        }
    }
}
