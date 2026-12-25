//! Drawing filled outlines (`DisplayCommand::FillPath`): their masks' atlas and their quads.

use crate::path_bands::{channels, mean, Bands};
use crate::{clip_polygon_to_rect, path_mask, ColorVertex, Renderer, TextureVertex};
use rustkit_layout::{PathPaint, PathShape, Rect};
use std::collections::BTreeMap;

/// Texture coordinates of a full texel of the path mask atlas.
const WHITE_TEXEL: [f32; 2] =
    [path_mask::WHITE.0 / path_mask::ATLAS as f32, path_mask::WHITE.1 / path_mask::ATLAS as f32];

/// Gradient bands a frame's outlines may go through. After that a gradient is drawn as its mean colour. An outline is
/// let in whole, so the last one can go past this by what it looks at itself: at most its bands times its tiles.
const BANDS_PER_FRAME: u64 = 250_000;

enum Fill {
    Flat([f32; 4]),
    Bands(Bands),
}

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
        self.place_path_masks();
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
        let spent = self.path_masks.work.bands;
        let paint = match paint {
            PathPaint::Color(color) => Fill::Flat(channels(color)),
            PathPaint::Bands { bands, .. } if spent + bands.len() as u64 > BANDS_PER_FRAME => Fill::Flat(mean(bands)),
            PathPaint::Bands { along, bands } => {
                self.path_masks.work.bands += bands.len() as u64;
                Fill::Bands(Bands::new(bands, *along, m))
            }
        };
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
            match &paint {
                Fill::Flat([r, g, b, a]) => {
                    let color = [*r, *g, *b, a * level];
                    let at = |x, y| TextureVertex { position: [x, y], tex_coords: texel(x, y), color };
                    self.push_path_quad([at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1)]);
                }
                Fill::Bands(bands) => {
                    for polygon in bands.touching([x0, y0, x1, y1], &mut self.path_masks.work.bands) {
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
        self.stats.path_band_tests = work.bands;
    }

    /// Copy the masks made since the last call to `PathAtlas::texels`; the next flush writes them (`write_path_masks`).
    fn place_path_masks(&mut self) {
        if self.path_masks.uploads.is_empty() {
            return;
        }
        let atlas = self.path_atlas.get_or_insert_with(|| PathAtlas::new(&self.device, &self.texture_bind_group_layout));
        for up in self.path_masks.uploads.drain(..) {
            atlas.place(&up);
        }
    }

    /// Bring the atlas's texture up to date, before a pass that draws from it is recorded. A place drawn from in this
    /// frame is not given to another mask in it (`PathMasks::make_room`), so what is written again between new masks
    /// is what is there, and it does not matter which of the frame's passes are submitted already.
    pub(super) fn write_path_masks(&mut self) {
        let Some(atlas) = &mut self.path_atlas else { return };
        let (writes, bytes) = atlas.write(&self.queue);
        self.path_masks.work.writes += writes;
        self.path_masks.work.written += bytes;
        self.stats.path_mask_writes = self.path_masks.work.writes;
        self.stats.path_mask_bytes = self.path_masks.work.written;
    }
}

/// The masks' texture and a copy of it here, so that new masks in one row of places go up in one write: each
/// `write_texture` allocates a buffer of its own, and a page of turning shapes makes thousands of pieces a frame.
pub(crate) struct PathAtlas {
    texture: wgpu::Texture,
    pub(crate) group: wgpu::BindGroup,
    texels: Vec<u8>,
    /// What the texture does not have yet, by the top of its row of places: from, to and height.
    rows: BTreeMap<u32, (u32, u32, u32)>,
}

impl PathAtlas {
    fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> Self {
        let side = path_mask::ATLAS;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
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
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Path Mask Bind Group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        });
        Self { texture, group, texels: vec![0; (side * side) as usize], rows: BTreeMap::new() }
    }

    fn place(&mut self, up: &path_mask::Upload) {
        for (y, row) in up.bytes.chunks_exact(up.w as usize).enumerate() {
            let at = (up.y as usize + y) * path_mask::ATLAS as usize + up.x as usize;
            self.texels[at..at + row.len()].copy_from_slice(row);
        }
        let (from, to, high) = self.rows.entry(up.y).or_insert((up.x, up.x + up.w, up.h));
        (*from, *to, *high) = ((*from).min(up.x), (*to).max(up.x + up.w), (*high).max(up.h));
    }

    /// The writes made and their bytes.
    fn write(&mut self, queue: &wgpu::Queue) -> (u64, u64) {
        let (mut writes, mut bytes) = (0, 0);
        for (y, (from, to, high)) in std::mem::take(&mut self.rows) {
            let (side, w) = (path_mask::ATLAS, to - from);
            let first = (y * side + from) as usize;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: from, y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &self.texels[first..first + ((high - 1) * side + w) as usize],
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(side), rows_per_image: Some(high) },
                wgpu::Extent3d { width: w, height: high, depth_or_array_layers: 1 },
            );
            writes += 1;
            bytes += u64::from(w * high);
        }
        (writes, bytes)
    }
}
