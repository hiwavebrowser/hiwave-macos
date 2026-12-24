//! Drawing filled outlines (`DisplayCommand::FillPath`): their masks' atlas and their quads.

use crate::{clip_polygon_to_rect, path_mask, ColorVertex, Renderer, TextureVertex};
use rustkit_css::Color;
use rustkit_layout::{PathPaint, PathShape, Rect};

/// Texture coordinates of a full texel of the path mask atlas.
const WHITE_TEXEL: [f32; 2] =
    [path_mask::WHITE.0 / path_mask::ATLAS as f32, path_mask::WHITE.1 / path_mask::ATLAS as f32];

impl Renderer {
    /// With outlines batched, move the color triangles pushed since `(v0, i0)` to their batch: a flush draws
    /// the colors first, and a shape's stroke goes over its fill.
    pub(super) fn join_paths(&mut self, v0: usize, i0: usize) {
        if self.path_vertices.is_empty() || self.color_indices.len() == i0 {
            return;
        }
        let vertices: Vec<ColorVertex> = self.color_vertices.drain(v0..).collect();
        let indices: Vec<u32> = self.color_indices.drain(i0..).collect();
        let at = |i: u32| {
            let v = vertices[i as usize - v0];
            TextureVertex { position: v.position, tex_coords: WHITE_TEXEL, color: v.color }
        };
        let mut i = 0;
        while i + 3 <= indices.len() {
            let t = &indices[i..];
            // Two triangles of a fan are one quad.
            if t.len() >= 6 && t[3] == t[0] && t[4] == t[2] {
                self.push_path_quad([at(t[0]), at(t[1]), at(t[2]), at(t[5])]);
                i += 6;
            } else {
                self.push_path_quad([at(t[0]), at(t[1]), at(t[2]), at(t[2])]);
                i += 3;
            }
        }
    }

    fn push_path_quad(&mut self, corners: [TextureVertex; 4]) {
        let base = self.path_vertices.len() as u32;
        self.path_vertices.extend_from_slice(&corners);
        self.path_indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    /// `FillPath`: the shape's mask (`path_mask`), its pieces drawn in the paint's colours.
    pub(super) fn draw_path(&mut self, shape: &PathShape, paint: &PathPaint) {
        let m = self.current_transform();
        let Some(((left, top), pieces)) = self.path_masks.mask(shape, m, self.viewport_size) else {
            return;
        };
        self.upload_path_masks();
        let (vw, vh) = (self.viewport_size.0 as f32, self.viewport_size.1 as f32);
        let mut seen = [0.0, 0.0, vw, vh];
        if let Some(clip) = self.clip_stack.last().map(|e| e.rect) {
            seen = [
                clip.x.max(0.0),
                clip.y.max(0.0),
                (clip.x + clip.width).min(vw),
                (clip.y + clip.height).min(vh),
            ];
        }
        let channels = |c: &Color| [c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, c.a];
        // The bands where they land, each with its box.
        type Band = (Vec<ColorVertex>, [f32; 4]);
        let bands: Vec<Band> = match paint {
            PathPaint::Color(_) => Vec::new(),
            PathPaint::Bands { bands, .. } => bands
                .iter()
                .map(|(points, colors)| {
                    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
                    let polygon = points.iter().zip(colors).map(|(&(x, y), color)| {
                        let position = [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
                        b = [b[0].min(position[0]), b[1].min(position[1]), b[2].max(position[0]), b[3].max(position[1])];
                        ColorVertex { position, color: channels(color) }
                    });
                    (polygon.collect(), b)
                })
                .collect(),
        };
        self.stats.path_band_tests += bands.len() as u64;
        for piece in pieces.iter() {
            let (px, py) = ((left + piece.x) as f32, (top + piece.y) as f32);
            let (x0, y0) = (px.max(seen[0]), py.max(seen[1]));
            let (x1, y1) = ((px + piece.w as f32).min(seen[2]), (py + piece.h as f32).min(seen[3]));
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            let texel = |x: f32, y: f32| match piece.texel {
                Some((u, v)) => {
                    let of = |texel: u16, d: f32| (texel as f32 + d / piece.scale as f32) / path_mask::ATLAS as f32;
                    [of(u, x - px), of(v, y - py)]
                }
                None => WHITE_TEXEL,
            };
            let level = piece.level as f32 / 255.0;
            match paint {
                PathPaint::Color(color) => {
                    let mut color = channels(color);
                    color[3] *= level;
                    let at = |x, y| TextureVertex { position: [x, y], tex_coords: texel(x, y), color };
                    self.push_path_quad([at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1)]);
                }
                PathPaint::Bands { .. } => {
                    for (polygon, b) in &bands {
                        self.stats.path_band_tests += 1;
                        if b[0] >= x1 || b[2] <= x0 || b[1] >= y1 || b[3] <= y0 {
                            continue;
                        }
                        let kept = clip_polygon_to_rect(polygon, Rect::new(x0, y0, x1 - x0, y1 - y0));
                        let at = |v: &ColorVertex| {
                            let [r, g, b, a] = v.color;
                            TextureVertex {
                                position: v.position,
                                tex_coords: texel(v.position[0], v.position[1]),
                                color: [r, g, b, a * level],
                            }
                        };
                        let mut i = 1;
                        while i + 1 < kept.len() {
                            let last = (i + 2).min(kept.len() - 1);
                            self.push_path_quad([at(&kept[0]), at(&kept[i]), at(&kept[i + 1]), at(&kept[last])]);
                            i += 2;
                        }
                    }
                }
            }
        }
        let work = self.path_masks.work;
        self.stats.path_masks_rasterized = work.rasterized;
        self.stats.path_masks_rough = work.rough;
        self.stats.path_mask_texels = work.texels;
    }

    /// Write the masks made since the last call to the atlas. A slot drawn from in this frame is never written
    /// again in it, so the order of these and the frame's passes does not matter.
    fn upload_path_masks(&mut self) {
        if self.path_masks.uploads.is_empty() {
            return;
        }
        if self.path_atlas.is_none() {
            let side = path_mask::ATLAS;
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Path Mask Atlas"),
                size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            // Nearest: a texel is a pixel, or a square of them.
            let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor::default());
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Path Mask Bind Group"),
                layout: &self.texture_bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                ],
            });
            self.path_atlas = Some((texture, group));
        }
        let Some((texture, _)) = &self.path_atlas else { return };
        for up in self.path_masks.uploads.drain(..) {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: up.x, y: up.y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &up.bytes,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(up.w), rows_per_image: Some(up.h) },
                wgpu::Extent3d { width: up.w, height: up.h, depth_or_array_layers: 1 },
            );
        }
    }
}
