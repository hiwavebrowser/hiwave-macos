//! Repeating raster backgrounds and masks cover the box with one texture
//! coordinate range. The sampler wraps only the repeating axes, including
//! the bilinear footprint across a tile boundary. For real gaps the
//! shader filters virtual transparent padding around the image.

use super::{clip_textured_rect, BackgroundRepeat, BackgroundSize, Rect, TextureCache};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Sampling {
    Clamp,
    X,
    Y,
    Both,
    /// Four floats per run. Positive xy wrap, nonpositive xy clamp.
    /// Positive zw encode a virtual grid and image extent. Negative zw
    /// encode the negated UV crop (with +1 for a wrapping origin).
    Spaced([f32; 4]),
}

impl Sampling {
    pub(super) fn for_mask(self) -> Self {
        match self {
            // On a clamped axis the full source spans 0..1. Wrapping
            // axes have a positive origin marker and span at least one tile.
            Self::Spaced([x, y, u, v]) if x >= 0.0 && y >= 0.0 && u <= -1.0 && v <= -1.0 => {
                axes(x > 0.0, y > 0.0)
            }
            _ => self,
        }
    }
}

/// Keep the regular binding for ordinary images, canvas and gradients.
/// Create each additional sampler once per device and each additional
/// binding only for a texture that actually needs that repeat mode.
pub(super) struct Repeats<T> {
    x: OnceLock<T>,
    y: OnceLock<T>,
    both: OnceLock<T>,
}

impl<T> Default for Repeats<T> {
    fn default() -> Self {
        Self {
            x: OnceLock::new(),
            y: OnceLock::new(),
            both: OnceLock::new(),
        }
    }
}

impl TextureCache {
    pub(super) fn image_binding(
        &self,
        device: &wgpu::Device,
        url: &str,
        sampling: Sampling,
    ) -> Option<&wgpu::BindGroup> {
        use wgpu::AddressMode::{ClampToEdge, Repeat};
        let cached = self.get(url)?;
        let groups = || cached.repeat_groups.get_or_init(Default::default);
        let samplers = &self.repeat_samplers;
        // Real gaps wrap the virtual grid in the shader and clamp the source.
        // With no padding the hardware sampler wraps the source itself.
        let sampling = match sampling {
            Sampling::Spaced([x, y, end, _]) if end < 0.0 => axes(x > 0.0, y > 0.0),
            mode => mode,
        };
        let (group, sampler, u, v) = match sampling {
            Sampling::Clamp | Sampling::Spaced(_) => return Some(&cached.bind_group),
            Sampling::X => (&groups().x, &samplers.x, Repeat, ClampToEdge),
            Sampling::Y => (&groups().y, &samplers.y, ClampToEdge, Repeat),
            Sampling::Both => (&groups().both, &samplers.both, Repeat, Repeat),
        };
        Some(group.get_or_init(|| {
            let sampler = sampler.get_or_init(|| {
                device.create_sampler(&wgpu::SamplerDescriptor {
                    address_mode_u: u,
                    address_mode_v: v,
                    mag_filter: wgpu::FilterMode::Linear,
                    min_filter: wgpu::FilterMode::Linear,
                    ..Default::default()
                })
            });
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("repeating image"),
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&cached.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            })
        }))
    }
}

fn axes(x: bool, y: bool) -> Sampling {
    match (x, y) {
        (true, true) => Sampling::Both,
        (true, false) => Sampling::X,
        (false, true) => Sampling::Y,
        (false, false) => Sampling::Clamp,
    }
}

/// The visible destination and UVs before the renderer applies transforms
/// and overflow clipping. Keep phase local even for large CSS offsets.
pub(super) fn quad(
    bounds: Rect,
    size: &BackgroundSize,
    position: (f32, f32),
    offset: (f32, f32),
    repeat: BackgroundRepeat,
    natural: (f32, f32),
) -> Option<(Rect, [f32; 4], Sampling)> {
    if !(bounds.width > 0.0 && bounds.height > 0.0 && natural.0 > 0.0 && natural.1 > 0.0) {
        return None;
    }
    let (w, h) = size.compute_size(bounds, natural.0, natural.1);
    if ![bounds.width, bounds.height, w, h]
        .iter()
        .all(|n| n.is_finite() && *n > 0.0)
    {
        return None;
    }
    let axis = |length: f32, tile: f32, fraction: f32, shift: f32, mut wrap: bool| {
        // Percentages resolve before `round` changes the period. Only an axis
        // with at least two `space` tiles ignores background-position.
        let mut start = (length - tile) * fraction + shift;
        let mut period = tile;
        if repeat == BackgroundRepeat::Space {
            match BackgroundRepeat::space_gap(length, tile) {
                Some(gap) => {
                    start = 0.0;
                    period += gap;
                }
                None => {
                    // Snap an inset destination, but retain the fractional
                    // source crop when a tile begins outside the box.
                    if start > 0.0 {
                        start = start.round();
                    }
                    wrap = false;
                }
            }
        } else if repeat == BackgroundRepeat::Round {
            period = BackgroundRepeat::round_period(length, tile);
        }
        if !period.is_finite() || period <= 0.0 {
            return None;
        }
        if wrap {
            let phase = (-start).rem_euclid(period) / period;
            // A single unshifted round tile clamps its outer edge texels.
            let wraps = repeat != BackgroundRepeat::Round || period != length || phase != 0.0;
            Some((0.0, length, phase, phase + length / period, wraps, period))
        } else {
            Some((start, tile, 0.0, 1.0, false, tile))
        }
    };
    let (x, width, left, right, wrap_x, period_x) =
        axis(bounds.width, w, position.0, offset.0, repeat.repeats_x())?;
    let (y, height, top, bottom, wrap_y, period_y) =
        axis(bounds.height, h, position.1, offset.1, repeat.repeats_y())?;
    let rect = Rect::new(bounds.x + x, bounds.y + y, width, height);
    let uv = [left, top, right, bottom];
    if !rect.x.is_finite() || !rect.y.is_finite() || !uv.iter().all(|n| n.is_finite()) {
        return None;
    }
    let (rect, uv) = clip_textured_rect(Some(bounds), rect, uv)?;
    let sampling = if repeat != BackgroundRepeat::Space {
        axes(wrap_x, wrap_y)
    } else if period_x > w || period_y > h {
        // Filter as if the padded tile had been painted to a whole-pixel
        // surface. Bound the virtual grid to keep half-texels representable
        // even with enormous CSS sizes. No texture is allocated.
        let grid = |period: f32, tile: f32, wrap: bool| {
            let size = period.ceil().clamp(1.0, 65_536.0);
            (if wrap { size } else { -size }, (tile / period) * size)
        };
        let (sx, tx) = grid(period_x, w, wrap_x);
        let (sy, ty) = grid(period_y, h, wrap_y);
        Sampling::Spaced([sx, sy, tx, ty])
    } else if (w, h) != natural || (!wrap_x && w > bounds.width) || (!wrap_y && h > bounds.height) {
        // A scaled tile needs premultiplied filtering even without gaps.
        // Preserve the source crop before overflow clips split the quad.
        let [left, top, right, bottom] = uv;
        Sampling::Spaced([if wrap_x { 1.0 } else { -left }, if wrap_y { 1.0 } else { -top }, -right, -bottom])
    } else {
        axes(wrap_x, wrap_y)
    };
    Some((rect, uv, sampling))
}

/// A clipped piece's UVs with whole tiles taken off the wrapping axes: the sampler repeats, so the
/// texels are the same, but the values the GPU interpolates across the piece stay small (a far piece
/// of a 50,000 px box would otherwise carry UVs in the tens of thousands, where an `f32` is coarse).
pub(super) fn rebase(tex: [f32; 4], sampling: Sampling) -> [f32; 4] {
    let [mut left, mut top, mut right, mut bottom] = tex;
    if matches!(sampling, Sampling::X | Sampling::Both)
        || matches!(sampling, Sampling::Spaced([x, _, _, _]) if x > 0.0)
    {
        let whole = left.min(right).floor();
        (left, right) = (left - whole, right - whole);
    }
    if matches!(sampling, Sampling::Y | Sampling::Both)
        || matches!(sampling, Sampling::Spaced([_, y, _, _]) if y > 0.0)
    {
        let whole = top.min(bottom).floor();
        (top, bottom) = (top - whole, bottom - whole);
    }
    [left, top, right, bottom]
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustkit_layout::BackgroundSize;

    fn size(w: f32, h: f32) -> BackgroundSize {
        BackgroundSize::Explicit { width: Some(w), height: Some(h) }
    }

    const BOX: fn() -> Rect = || Rect::new(10.0, 20.0, 120.0, 80.0);

    /// `repeat` tiles of a 6x4 image at 17x11 px: one quad over the box, the phase in the UVs.
    #[test]
    fn a_repeat_is_one_quad_whose_uvs_carry_the_position() {
        let (rect, uv, sampling) =
            quad(BOX(), &size(17.0, 11.0), (0.0, 0.0), (5.0, 3.0), BackgroundRepeat::Repeat, (6.0, 4.0)).unwrap();
        assert_eq!(sampling, Sampling::Both);
        assert_eq!((rect.x, rect.y, rect.width, rect.height), (10.0, 20.0, 120.0, 80.0));
        // The first tile starts 5 px in, so the box's left edge shows the last 12 px of the previous tile.
        assert!((uv[0] - 12.0 / 17.0).abs() < 1e-5, "{uv:?}");
        assert!((uv[2] - (12.0 / 17.0 + 120.0 / 17.0)).abs() < 1e-4, "{uv:?}");
        assert!((uv[1] - 8.0 / 11.0).abs() < 1e-5, "{uv:?}");
    }

    /// Chrome 159 paints this 17x11 background from a 17.140625x11.421875 tile.
    /// The percentage position is resolved on the original 17x11 size.
    #[test]
    fn round_uses_the_layout_grid_and_preserves_the_original_position() {
        let (tile_w, tile_h) = (17.140625, 11.421875);
        let (_, uv, sampling) =
            quad(BOX(), &size(17.0, 11.0), (0.0, 0.0), (5.0, 3.0), BackgroundRepeat::Round, (6.0, 4.0)).unwrap();
        assert_eq!(sampling, Sampling::Both);
        let phase = (tile_w - 5.0) / tile_w;
        assert!((uv[0] - phase).abs() < 1e-5, "{uv:?}");
        assert!((uv[2] - uv[0] - 120.0 / tile_w).abs() < 1e-5, "{uv:?}");
        assert!((uv[3] - uv[1] - 80.0 / tile_h).abs() < 1e-5, "{uv:?}");
        let (_, centered, _) =
            quad(BOX(), &size(17.0, 11.0), (0.5, 0.5), (0.0, 0.0), BackgroundRepeat::Round, (6.0, 4.0)).unwrap();
        assert!((centered[0] - (4.0 - 51.5 / tile_w)).abs() < 1e-5, "{centered:?}");
        assert!((centered[1] - (4.0 - 34.5 / tile_h)).abs() < 1e-5, "{centered:?}");
        // An integer fit keeps its exact count.
        let (_, uv0, _) =
            quad(BOX(), &size(40.0, 20.0), (0.0, 0.0), (0.0, 0.0), BackgroundRepeat::Round, (6.0, 4.0)).unwrap();
        assert_eq!(uv0, [0.0, 0.0, 3.0, 4.0]);
        let even = Rect::new(0.0, 0.0, 100.0, 100.0);
        let (_, uvc, _) =
            quad(even, &size(50.0, 50.0), (0.5, 0.5), (0.0, 0.0), BackgroundRepeat::Round, (6.0, 4.0)).unwrap();
        assert!((uvc[0] - 0.5).abs() < 1e-5 && (uvc[2] - uvc[0] - 2.0).abs() < 1e-5, "{uvc:?}");
    }

    #[test]
    fn space_only_positions_axes_that_cannot_fit_two_tiles() {
        let tiles = super::super::background_tile_quads(
            BOX(), &size(95.0, 23.0), (0.5, 1.0), (-3.25, 1.0), BackgroundRepeat::Space, 4.0, 4.0,
        );
        assert_eq!(tiles.len(), 3);
        for (i, (rect, uv)) in tiles.iter().enumerate() {
            assert_eq!((rect.x, rect.y, rect.width, rect.height), (19.25, 20.0 + 28.5 * i as f32, 95.0, 23.0));
            assert_eq!(*uv, [0.0, 0.0, 1.0, 1.0]);
        }
    }

    #[test]
    fn round_clamps_only_axes_covered_by_a_single_unshifted_tile() {
        let area = Rect::new(0.0, 0.0, 117.0, 77.0);
        let (rect, uv, mode) = quad(area, &size(64.0, 64.0), (0.0, 0.0), (0.0, 0.0), BackgroundRepeat::Round, (4.0, 4.0)).unwrap();
        assert_eq!(mode, Sampling::X);
        assert_eq!((rect.width, rect.height), (117.0, 77.0));
        assert_eq!(uv, [0.0, 0.0, 2.0, 1.0]);
        let (_, _, mode) = quad(area, &size(64.0, 64.0), (0.0, 0.0), (0.0, -3.5), BackgroundRepeat::Round, (4.0, 4.0)).unwrap();
        assert_eq!(mode, Sampling::Both);
    }

    #[test]
    fn space_uses_layout_units_for_the_gap() {
        let area = Rect::new(0.0, 0.0, 117.0, 77.0);
        let tiles = rustkit_layout::background_tiles(
            area, &size(14.0, 14.0), (0.5, 0.5), (-3.25, 1.0), BackgroundRepeat::Space, 4.0, 4.0,
        );
        assert_eq!(tiles.len(), 40);
        // Five pixels split between seven gaps give 45/64 px per gap.
        assert_eq!((tiles[1].x, tiles[8].y), (14.703125, 15.75));
    }

    /// repeat-x wraps only x: y is one clamped tile at its position.
    #[test]
    fn repeat_x_clamps_y() {
        let (rect, uv, sampling) =
            quad(BOX(), &size(17.0, 11.0), (0.0, 0.0), (0.0, 30.0), BackgroundRepeat::RepeatX, (6.0, 4.0)).unwrap();
        assert_eq!(sampling, Sampling::X);
        assert_eq!((rect.y, rect.height), (50.0, 11.0));
        assert_eq!((uv[1], uv[3]), (0.0, 1.0));
    }

    /// A very large offset keeps the phase small, and a tall box of tiny tiles keeps its UV span finite.
    #[test]
    fn large_offsets_and_tall_boxes_stay_finite() {
        let tall = Rect::new(0.0, 0.0, 100.0, 50_000.0);
        let (_, uv, _) =
            quad(tall, &size(2.0, 2.0), (0.0, 0.0), (1.0e7 + 0.25, 1.0e7 + 0.5), BackgroundRepeat::Repeat, (2.0, 2.0))
                .unwrap();
        assert!(uv.iter().all(|n| n.is_finite()), "{uv:?}");
        assert!((uv[3] - uv[1] - 25_000.0).abs() < 1.0, "{uv:?}");
        assert!((0.0..1.0).contains(&uv[0]) && (0.0..1.0).contains(&uv[1]), "{uv:?}");
    }

    /// A far piece of a tall repeat keeps its phase and loses its whole tiles; a clamped axis is untouched.
    #[test]
    fn rebase_takes_whole_tiles_off_the_wrapping_axes_only() {
        let far = [0.25, 24_999.75, 3.25, 25_010.5];
        let both = rebase(far, Sampling::Both);
        assert_eq!(both, [0.25, 0.75, 3.25, 11.5]);
        assert_eq!(rebase(far, Sampling::X), [0.25, 24_999.75, 3.25, 25_010.5], "y is clamped: its UVs are the image's");
        assert_eq!(rebase(far, Sampling::Y), [0.25, 0.75, 3.25, 11.5]);
        assert_eq!(rebase(far, Sampling::Clamp), far);
        let flipped = rebase([5.5, 0.0, 2.5, 1.0], Sampling::X);
        assert_eq!(flipped, [3.5, 0.0, 0.5, 1.0], "the smaller end sets the whole tiles");
    }
}
