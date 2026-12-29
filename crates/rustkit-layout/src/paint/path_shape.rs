//! A filled vector outline as one display command (`DisplayCommand::FillPath`).

use crate::{path_data::Segment, Rect};
use rustkit_css::Color;
use std::hash::{Hash, Hasher};

/// Closed contours filled together, so a pixel their edges cross can be given its coverage by the whole shape.
///
/// Curves are kept: the renderer cuts them into lines for the size they are drawn at. The points are kept from
/// `origin`, rounded to 1/256 px: the same icon in two places is the same shape, and
/// `key` finds the coverage the renderer has already worked out for it.
#[derive(Debug, Clone, PartialEq)]
pub struct PathShape {
    key: u128,
    origin: (f32, f32),
    size: (f32, f32),
    even_odd: bool,
    exact: bool,
    contours: Vec<Vec<Segment>>,
}

impl PathShape {
    /// Contours as `path_data::outline` gives them. `None` when nothing is inside. `exact` is for circles,
    /// ellipses and rects, whose edges Chrome gives fine greys at any size; a path's depend on its size
    /// (`rustkit_renderer::path_mask`).
    pub fn new(mut contours: Vec<Vec<Segment>>, even_odd: bool, exact: bool) -> Option<Self> {
        for contour in &mut contours {
            contour.retain(|segment| segment.points().all(|(x, y)| x.is_finite() && y.is_finite()));
        }
        contours.retain(|contour| contour.len() >= 2);
        let (mut x0, mut y0, mut x1, mut y1) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
        for (x, y) in contours.iter().flatten().flat_map(Segment::points) {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        let size = (x1 - x0, y1 - y0);
        if !(size.0 > 0.0 && size.1 > 0.0 && size.0.is_finite() && size.1.is_finite()) {
            return None;
        }
        let rounded = |v: f32| (v * 256.0).round() / 256.0;
        // Two hashes, so that two shapes with one key are not to be met with.
        let mut hashers = [0u8, 1].map(|seed| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (seed, even_odd, exact, contours.len()).hash(&mut hasher);
            hasher
        });
        for contour in &mut contours {
            hashers.iter_mut().for_each(|hasher| contour.len().hash(hasher));
            for segment in contour {
                *segment = segment.map(|(x, y)| (rounded(x - x0), rounded(y - y0)));
                for hasher in &mut hashers {
                    std::mem::discriminant(segment).hash(hasher);
                    for (x, y) in segment.points() {
                        (x.to_bits(), y.to_bits()).hash(hasher);
                    }
                }
            }
        }
        let [a, b] = hashers.map(|hasher| u128::from(hasher.finish()));
        Some(Self { key: (a << 64) | b, origin: (x0, y0), size, even_odd, exact, contours })
    }

    /// The same for the same contours under the same rule, wherever they are.
    pub fn key(&self) -> u128 {
        self.key
    }

    pub fn origin(&self) -> (f32, f32) {
        self.origin
    }

    /// The shape in px `zoom` times as small (`scale_command`).
    pub(super) fn scaled(&self, zoom: f32) -> Self {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (self.key, zoom.to_bits()).hash(&mut hasher);
        let low = hasher.finish();
        1u8.hash(&mut hasher);
        let rounded = |v: f32| (v * zoom * 256.0).round() / 256.0;
        let contour = |c: &Vec<Segment>| c.iter().map(|s| s.map(|(x, y)| (rounded(x), rounded(y)))).collect::<Vec<_>>();
        Self {
            key: (u128::from(hasher.finish()) << 64) | u128::from(low),
            origin: (self.origin.0 * zoom, self.origin.1 * zoom),
            size: (self.size.0 * zoom, self.size.1 * zoom),
            contours: self.contours.iter().map(contour).collect(),
            ..*self
        }
    }

    /// The box of every point, a curve's control points included.
    pub fn bounds(&self) -> Rect {
        Rect::new(self.origin.0, self.origin.1, self.size.0, self.size.1)
    }

    pub fn even_odd(&self) -> bool {
        self.even_odd
    }

    pub fn exact(&self) -> bool {
        self.exact
    }

    /// The contours, from `origin`.
    pub fn contours(&self) -> &[Vec<Segment>] {
        &self.contours
    }
}

/// A convex polygon and the colour at each of its points.
pub type Band = (Vec<(f32, f32)>, Vec<Color>);

/// What a `FillPath` is filled with.
#[derive(Debug, Clone, PartialEq)]
pub enum PathPaint {
    Color(Color),
    /// A gradient: convex polygons that cover the shape's box between them, a colour at each point (as
    /// `DisplayCommand::GradientPolygon`). They have hard edges, so where two meet each pixel is in one.
    /// They follow one another in the direction `along`, or are rows of such ones side by side.
    Bands { along: (f32, f32), bands: Vec<Band> },
}

impl PathPaint {
    pub fn for_each_color(&mut self, mut change: impl FnMut(&mut Color)) {
        match self {
            PathPaint::Color(color) => change(color),
            PathPaint::Bands { bands, .. } => bands.iter_mut().flat_map(|(_, colors)| colors).for_each(change),
        }
    }

    /// Whether any of it shows.
    pub fn visible(&self) -> bool {
        match self {
            PathPaint::Color(color) => color.a > 0.0,
            PathPaint::Bands { bands, .. } => bands.iter().flat_map(|(_, colors)| colors).any(|c| c.a > 0.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn polygon(points: &[(f32, f32)]) -> Vec<Segment> {
        points.iter().map(|&p| Segment::Line(p)).collect()
    }

    fn square(x: f32, y: f32, side: f32) -> Vec<Segment> {
        polygon(&[(x, y), (x + side, y), (x + side, y + side), (x, y + side)])
    }

    #[test]
    fn a_shape_has_one_key_wherever_it_is() {
        let shape = |contour| PathShape::new(vec![contour], false, false).expect("a shape");
        let here = shape(square(3.25, 4.5, 10.0));
        let there = shape(square(1003.25, 20004.5, 10.0));
        assert_eq!(here.key(), there.key());
        assert_eq!(here.contours(), there.contours());
        assert_eq!(there.bounds(), Rect::new(1003.25, 20004.5, 10.0, 10.0));
        assert_ne!(here.key(), shape(square(3.25, 4.5, 11.0)).key());
        assert_ne!(here.key(), PathShape::new(vec![square(3.25, 4.5, 10.0)], true, false).unwrap().key());
    }

    #[test]
    fn a_scaled_shape_is_scaled_all_over_and_has_its_own_key() {
        let here = PathShape::new(vec![square(3.25, 4.5, 10.0)], false, true).expect("a shape");
        let twice = here.scaled(2.0);
        assert_eq!(twice.bounds(), Rect::new(6.5, 9.0, 20.0, 20.0));
        assert_eq!(twice.contours(), &[square(0.0, 0.0, 20.0)]);
        assert_eq!((twice.even_odd(), twice.exact()), (false, true));
        assert_ne!(twice.key(), here.key());
        let there = PathShape::new(vec![square(103.25, 4.5, 10.0)], false, true).expect("a shape");
        assert_eq!(twice.key(), there.scaled(2.0).key(), "one mask for the same icon in two places");
    }

    #[test]
    fn what_encloses_nothing_is_no_shape() {
        assert_eq!(PathShape::new(vec![], false, false), None);
        assert_eq!(PathShape::new(vec![polygon(&[(0.0, 0.0), (5.0, 0.0), (9.0, 0.0)])], false, false), None);
        assert_eq!(PathShape::new(vec![polygon(&[(f32::NAN, 0.0), (f32::INFINITY, 5.0), (1.0, 2.0)])], false, false), None);
    }
}
