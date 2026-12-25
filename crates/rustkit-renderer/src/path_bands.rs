//! A gradient's bands where they are drawn, found by place: a piece of an outline looks at those it touches, not at
//! every one.

use crate::ColorVertex;
use rustkit_css::Color;
use rustkit_layout::Band;
use std::ops::Range;

pub(crate) struct Bands {
    /// Each with its box.
    bands: Vec<(Vec<ColorVertex>, [f32; 4])>,
    /// The direction the bands follow one another in, and the one rows of them do.
    along: [f64; 2],
    across: [f64; 2],
    /// The bands' places in `along`, row after row.
    places: Places,
    rows: Vec<Range<usize>>,
    /// The rows' places in `across`.
    sides: Places,
}

/// Where things start and end in one direction. They are about in order; each start is lowered to the least after
/// it and each end raised to the most before it, so both are in order and none is missed.
#[derive(Default)]
struct Places {
    starts: Vec<f64>,
    ends: Vec<f64>,
}

impl Places {
    fn push(&mut self, range: impl Iterator<Item = (f64, f64)>) {
        let first = self.starts.len();
        for (start, end) in range {
            let before = if self.ends.len() > first { self.ends[self.ends.len() - 1] } else { end };
            self.starts.push(start);
            self.ends.push(end.max(before));
        }
        for i in (first + 1..self.starts.len()).rev() {
            self.starts[i - 1] = self.starts[i - 1].min(self.starts[i]);
        }
    }

    /// Those of `within` that touch `(from, to)`.
    fn touching(&self, within: Range<usize>, (from, to): (f64, f64)) -> Range<usize> {
        let first = within.start + self.ends[within.clone()].partition_point(|end| *end <= from);
        let last = within.start + self.starts[within].partition_point(|start| *start < to);
        first..last.max(first)
    }
}

/// A box (its corners) seen in a direction.
fn seen(b: [f32; 4], d: [f64; 2]) -> (f64, f64) {
    let [x0, y0, x1, y1] = b.map(f64::from);
    let ((ax, bx), (ay, by)) = ((x0 * d[0], x1 * d[0]), (y0 * d[1], y1 * d[1]));
    (ax.min(bx) + ay.min(by), ax.max(bx) + ay.max(by))
}

impl Bands {
    /// `bands` through the transform `m`.
    pub(crate) fn new(bands: &[Band], along: (f32, f32), m: [f32; 6]) -> Self {
        // A direction square to a line stays so under the inverse's transpose.
        let turned = |x: f32, y: f32| {
            let (x, y, m) = (f64::from(x), f64::from(y), m.map(f64::from));
            let side = (m[0] * m[3] - m[1] * m[2]).signum();
            [(m[3] * x - m[1] * y) * side, (m[0] * y - m[2] * x) * side]
        };
        let (along, across) = (turned(along.0, along.1), turned(along.1, -along.0));
        let range = |polygon: &[ColorVertex], d: [f64; 2]| {
            polygon.iter().fold((f64::MAX, f64::MIN), |(from, to), v| {
                let at = f64::from(v.position[0]) * d[0] + f64::from(v.position[1]) * d[1];
                (from.min(at), to.max(at))
            })
        };
        let bands: Vec<_> = bands
            .iter()
            .map(|(points, colors)| {
                let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
                let polygon = points.iter().zip(colors).map(|(&(x, y), color)| {
                    let position = [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
                    b = [b[0].min(position[0]), b[1].min(position[1]), b[2].max(position[0]), b[3].max(position[1])];
                    ColorVertex { position, color: channels(color) }
                });
                (polygon.collect::<Vec<_>>(), b)
            })
            .collect();
        let at: Vec<(f64, f64)> = bands.iter().map(|(polygon, _)| range(polygon, along)).collect();
        // A row ends where the next band starts well before this one.
        let mut rows = Vec::new();
        let mut first = 0;
        for i in 1..=at.len() {
            if i == at.len() || at[i].0 < at[i - 1].0 - (at[i - 1].1 - at[i - 1].0) / 2.0 {
                rows.push(first..i);
                first = i;
            }
        }
        let (mut places, mut sides) = (Places::default(), Places::default());
        rows.iter().for_each(|row: &Range<usize>| places.push(at[row.clone()].iter().copied()));
        sides.push(rows.iter().map(|row| {
            bands[row.clone()].iter().map(|(polygon, _)| range(polygon, across)).fold((f64::MAX, f64::MIN), |a, b| (a.0.min(b.0), a.1.max(b.1)))
        }));
        Self { bands, along, across, places, rows, sides }
    }

    /// The bands whose box touches the box `b`, and how many were looked at.
    pub(crate) fn touching(&self, b: [f32; 4], looked_at: &mut u64) -> Vec<&[ColorVertex]> {
        let mut found = Vec::new();
        for row in self.sides.touching(0..self.rows.len(), seen(b, self.across)) {
            let range = self.places.touching(self.rows[row].clone(), seen(b, self.along));
            *looked_at += 1 + range.len() as u64;
            found.extend(
                self.bands[range].iter().filter(|(_, c)| c[0] < b[2] && c[2] > b[0] && c[1] < b[3] && c[3] > b[1]).map(|(p, _)| &p[..]),
            );
        }
        found
    }
}

pub(crate) fn channels(c: &Color) -> [f32; 4] {
    [c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, c.a]
}

/// One colour for all of `bands`: the mean of up to 64 of them.
pub(crate) fn mean(bands: &[Band]) -> [f32; 4] {
    let mut sum = [0.0; 4];
    let mut count = 0.0;
    for color in bands.iter().step_by(bands.len().div_ceil(64).max(1)).filter_map(|(_, colors)| colors.first()) {
        let c = channels(color);
        // Weighed by alpha, as they would blend.
        sum = [sum[0] + c[0] * c[3], sum[1] + c[1] * c[3], sum[2] + c[2] * c[3], sum[3] + c[3]];
        count += 1.0;
    }
    let alpha = f32::max(sum[3], f32::MIN_POSITIVE);
    [sum[0] / alpha, sum[1] / alpha, sum[2] / alpha, sum[3] / f32::max(count, 1.0)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip_polygon_to_rect;
    use rustkit_layout::Rect;

    fn band(points: Vec<(f32, f32)>) -> Band {
        let colors = vec![Color::BLACK; points.len()];
        (points, colors)
    }

    #[test]
    fn no_band_a_piece_touches_is_missed() {
        // A grid of columns with gaps, as a gradient with clear parts leaves; and strips across a box, slanted.
        let cell = |i: usize| {
            let (x, y) = ((i / 20) as f32 * 9.7, (i % 20) as f32 * 7.3);
            band(vec![(x, y), (x + 9.7, y), (x + 9.7, y + 7.3), (x, y + 7.3)])
        };
        let grid: Vec<Band> = (0..400).filter(|i| i * 7 % 11 != 0 && i / 20 != 6).map(cell).collect();
        let strips = |dx: f32, dy: f32| -> Vec<Band> {
            let long = dx.hypot(dy);
            let (dx, dy) = (dx / long, dy / long);
            let at = |t: f32, s: f32| (100.0 + dx * t - dy * s, 70.0 + dy * t + dx * s);
            // The thinner ones are at the start.
            let edge = |i: usize| (i * i) as f32 / 40.0 - 130.0;
            (0..100).map(|i| band(vec![at(edge(i), -200.0), at(edge(i + 1), -200.0), at(edge(i + 1), 200.0), at(edge(i), 200.0)])).collect()
        };
        let cases = [
            ("grid", grid, (0.0, 1.0)),
            ("strips to the right", strips(1.0, 0.0), (1.0, 0.0)),
            ("slanted strips", strips(3.0, -4.0), (0.6, -0.8)),
            ("nearly level strips", strips(0.01, 1.0), (0.0099995, 0.99995)),
            // Only the speed depends on the direction.
            ("a wrong direction", strips(3.0, -4.0), (0.0, 1.0)),
        ];
        let transforms = [
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 1.0, 190.0, 3.5],
            [0.8, 0.6, -0.6, 0.8, 90.0, -20.0],
            [1.3, 0.2, 0.9, -0.7, -40.0, 100.0],
        ];
        for (name, bands, along) in &cases {
            for m in transforms {
                let placed = Bands::new(bands, *along, m);
                let every = |b: [f32; 4]| -> Vec<Vec<[f32; 2]>> {
                    let rect = Rect::new(b[0], b[1], b[2] - b[0], b[3] - b[1]);
                    let cut = placed.bands.iter().map(|(polygon, _)| polygon);
                    cut.filter(|polygon| {
                        let kept = clip_polygon_to_rect(polygon, rect);
                        let xs = || kept.iter().map(|v| v.position[0]);
                        let ys = || kept.iter().map(|v| v.position[1]);
                        let over = |least: f32, most: f32| most - least > 1e-3;
                        over(xs().fold(f32::MAX, f32::min), xs().fold(f32::MIN, f32::max))
                            && over(ys().fold(f32::MAX, f32::min), ys().fold(f32::MIN, f32::max))
                    })
                    .map(|polygon| polygon.iter().map(|v| v.position).collect())
                    .collect()
                };
                let mut touched = 0;
                for i in 0..200 {
                    let (x, y) = ((i * 37 % 220) as f32 - 10.0, (i * 53 % 170) as f32 - 10.0);
                    let b = [x, y, x + 1.0 + (i % 16) as f32, y + 1.0 + (i % 5 * 4) as f32];
                    let found: Vec<Vec<[f32; 2]>> =
                        placed.touching(b, &mut 0).iter().map(|p| p.iter().map(|v| v.position).collect()).collect();
                    for polygon in every(b) {
                        touched += 1;
                        assert_eq!(found.iter().filter(|p| **p == polygon).count(), 1, "{name}, {m:?}: {b:?}");
                    }
                }
                assert!(touched > 100, "{name}, {m:?}: {touched}");
            }
        }
    }

    #[test]
    fn a_mean_weighs_colours_by_their_alpha() {
        let of = |r: u8, a: f32| (vec![(0.0, 0.0)], vec![Color::new(r, 0, 0, a)]);
        assert_eq!(mean(&[of(255, 1.0), of(0, 0.0)]), [1.0, 0.0, 0.0, 0.5]);
        assert_eq!(mean(&[]), [0.0; 4]);
    }
}
