//! Repeating raster backgrounds and masks cover the box with one texture
//! coordinate range. The sampler wraps only the repeating axes, including
//! the bilinear footprint across a tile boundary. Spaced tiles have gaps
//! and keep the individual placement path.

use super::{clip_textured_rect, BackgroundRepeat, BackgroundSize, Rect, TextureCache};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sampling {
    Clamp,
    X,
    Y,
    Both,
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
        let (group, sampler, u, v) = match sampling {
            Sampling::Clamp => return Some(&cached.bind_group),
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
    let sampling = match repeat {
        BackgroundRepeat::Repeat | BackgroundRepeat::Round => Sampling::Both,
        BackgroundRepeat::RepeatX => Sampling::X,
        BackgroundRepeat::RepeatY => Sampling::Y,
        BackgroundRepeat::NoRepeat => Sampling::Clamp,
        BackgroundRepeat::Space => return None,
    };
    let axis = |length: f32, tile: f32, fraction: f32, shift: f32, wrap: bool| {
        if repeat == BackgroundRepeat::Round {
            return (0.0, length, 0.0, (length / tile).round().max(1.0));
        }
        let start = (length - tile) * fraction + shift;
        if wrap {
            let phase = (-start).rem_euclid(tile) / tile;
            (0.0, length, phase, phase + length / tile)
        } else {
            (start, tile, 0.0, 1.0)
        }
    };
    let (x, width, left, right) = axis(
        bounds.width,
        w,
        position.0,
        offset.0,
        matches!(sampling, Sampling::X | Sampling::Both),
    );
    let (y, height, top, bottom) = axis(
        bounds.height,
        h,
        position.1,
        offset.1,
        matches!(sampling, Sampling::Y | Sampling::Both),
    );
    let rect = Rect::new(bounds.x + x, bounds.y + y, width, height);
    let uv = [left, top, right, bottom];
    if !rect.x.is_finite() || !rect.y.is_finite() || !uv.iter().all(|n| n.is_finite()) {
        return None;
    }
    let (rect, uv) = clip_textured_rect(Some(bounds), rect, uv)?;
    Some((rect, uv, sampling))
}
