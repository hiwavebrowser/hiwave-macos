//! Clipped image, tile and glyph quads. Keep a single piece inline and reuse
//! the rounded clipper's own list when it splits a quad across pixel rows.
use super::{clip_quad_to_rounded, clip_textured_under, quad_corners_under, quad_inside_rounded, ClipEntry, QuadSpace, Rect, RectExt};

pub(super) fn corners(
    m: [f32; 6],
    clip: Option<&ClipEntry>,
    rect: Rect,
    tex: [f32; 4],
    rows: (f32, f32),
) -> impl Iterator<Item = ([[f32; 2]; 4], [f32; 4], f32)> {
    let (space, pieces) = clip_textured_pieces_under(m, clip, rect, tex, rows);
    // Snapshot the matrix so callers can change the clip or append vertices while iterating.
    pieces.map(move |(g, tex, coverage)| {
        let corners = match space {
            QuadSpace::Screen => [
                [g.x, g.y],
                [g.x + g.width, g.y],
                [g.x + g.width, g.y + g.height],
                [g.x, g.y + g.height],
            ],
            QuadSpace::Document => quad_corners_under(m, g),
        };
        (corners, tex, coverage)
    })
}

pub(super) enum Pieces {
    Empty,
    Whole(Rect, [f32; 4]),
    Rounded {
        quad: Rect,
        origin: [f32; 2],
        scale: [f32; 2],
        cells: std::vec::IntoIter<(Rect, f32)>,
    },
}

pub(super) fn clip_textured_pieces_under(
    m: [f32; 6],
    clip: Option<&ClipEntry>,
    rect: Rect,
    tex: [f32; 4],
    rows: (f32, f32),
) -> (QuadSpace, Pieces) {
    let Some((quad, tex, space)) = clip_textured_under(m, clip.map(|entry| entry.rect), rect, tex)
    else {
        return (QuadSpace::Screen, Pieces::Empty);
    };
    // Under rotation or skew only the rectangular part applies, as for colour quads.
    let rounded = match (space, clip) {
        (QuadSpace::Screen, Some(entry)) => entry.rounded.as_slice(),
        _ => &[],
    };
    if rounded.is_empty() || quad_inside_rounded(quad, rounded) {
        return (space, Pieces::Whole(quad, tex));
    }

    let pieces = Pieces::Rounded {
        quad,
        origin: [tex[0], tex[1]],
        scale: [(tex[2] - tex[0]) / quad.width, (tex[3] - tex[1]) / quad.height],
        cells: clip_quad_to_rounded(quad, rounded, rows).into_iter(),
    };
    (space, pieces)
}

impl Iterator for Pieces {
    type Item = (Rect, [f32; 4], f32);

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Empty => None,
            Self::Whole(quad, tex) => {
                let piece = (*quad, *tex, 1.0);
                *self = Self::Empty;
                Some(piece)
            }
            Self::Rounded { quad, origin, scale, cells } => cells.find_map(|(cell, coverage)| {
                // Antialiased end cells cover whole pixels. Keep only the part with texels.
                let piece = cell.intersect(quad)?;
                if piece.width <= 0.0 || piece.height <= 0.0 {
                    return None;
                }
                let u = origin[0] + (piece.x - quad.x) * scale[0];
                let v = origin[1] + (piece.y - quad.y) * scale[1];
                Some((piece, [u, v, u + piece.width * scale[0], v + piece.height * scale[1]], coverage))
            }),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Self::Empty => (0, Some(0)),
            Self::Whole(..) => (1, Some(1)),
            Self::Rounded { cells, .. } => (0, Some(cells.len())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{clip_entry_for, EVERY_ROW, IDENTITY_2D};

    #[test]
    fn whole_and_culled_quads_need_no_cell_list() {
        let clip = clip_entry_for(None, Rect::new(0., 0., 80., 80.), rustkit_layout::BorderRadius::uniform(10.));
        let uv = [0.25, 0., 0.75, 1.];
        let inner = Rect::new(20., 20., 8., 12.);
        let outside = Rect::new(81., 81., 8., 12.);
        let pieces = |r| clip_textured_pieces_under(IDENTITY_2D, Some(&clip), r, uv, EVERY_ROW).1;
        assert!(matches!(pieces(outside), Pieces::Empty));
        let mut one = pieces(inner);
        assert!(matches!(one, Pieces::Whole(..)));
        assert_eq!(one.size_hint(), (1, Some(1)));
        assert_eq!(one.next(), Some((inner, uv, 1.0)));
        assert_eq!(one.size_hint(), (0, Some(0)));
        assert_eq!(one.next(), None);
    }

    #[test]
    fn rotated_corners_keep_their_texels_after_the_clip_is_dropped() {
        let m = [0., 1., -1., 0., 50., 5.];
        let uv = [0., 0.25, 1., 0.75];
        let mut pieces = {
            let clip = clip_entry_for(None, Rect::new(0., 0., 80., 80.), rustkit_layout::BorderRadius::uniform(0.));
            corners(m, Some(&clip), Rect::new(1., 2., 4., 8.), uv, EVERY_ROW)
        };
        assert_eq!(pieces.next(), Some(([[48., 6.], [48., 10.], [40., 10.], [40., 6.]], uv, 1.)));
        assert_eq!(pieces.next(), None);
    }
}
