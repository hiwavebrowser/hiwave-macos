//! Bounded LRU GPU texture cache supporting `Rgba8Unorm` (images/canvases/gradients) and
//! `Bgra8Unorm` (zero-swizzle macOS video frames).

use std::collections::HashMap;

use rustkit_layout::{ObjectFit, Rect};

use crate::image_repeat;
use crate::image_scale::downscale_rgba_to_fit;

/// Maximum GPU texture memory retained in [`TextureCache`] before evicting least-recently-used
/// entries (256 MiB).
const TEXTURE_CACHE_MAX_BYTES: usize = 256 * 1024 * 1024;

/// Cached texture entry.
pub struct CachedTexture {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub bind_group: wgpu::BindGroup,
    pub width: u32,
    pub height: u32,
    /// Estimated VRAM footprint in bytes (`tex_w * tex_h * 4`).
    bytes: usize,
    /// Monotonic frame/access tick for LRU eviction.
    last_used: u64,
    /// Pixel format (`Rgba8Unorm` for images/canvases, `Bgra8Unorm` for zero-swizzle macOS video).
    format: wgpu::TextureFormat,
    /// The texels are premultiplied by alpha (a canvas bitmap), so a quad
    /// filters them premultiplied and unpremultiplies after (blit.wgsl).
    pub premultiplied: bool,
    pub(crate) repeat_groups: std::sync::OnceLock<Box<image_repeat::Repeats<wgpu::BindGroup>>>,
}

/// The vertex colour's red channel that marks a quad's texture as
/// premultiplied for blit.wgsl (a real colour channel is never negative).
pub(crate) const PREMULTIPLIED_TEXELS: f32 = -1.0;

/// The screen rect and texture coordinates `[u0, v0, u1, v1]` a replaced
/// image paints with: `object-fit`/`object-position` (CSS Images 3 §5.5,
/// §5.6) resolved against the texture's intrinsic size, clipped to the
/// content box. `cover` therefore crops by UV instead of squashing the
/// whole texture into the box.
pub(crate) fn image_paint_quad(
    content_box: Rect,
    natural: (f32, f32),
    object_fit: ObjectFit,
    object_position: (f32, f32),
    object_position_offset: (f32, f32),
) -> Option<(Rect, [f32; 4])> {
    object_fit.paint_quad(
        content_box,
        natural.0,
        natural.1,
        object_position,
        object_position_offset,
    )
}

/// Texture cache for images, canvases, gradients, and video frames.
pub struct TextureCache {
    pub(crate) textures: HashMap<String, CachedTexture>,
    total_bytes: usize,
    access_tick: u64,
    /// How many textures went to make room.
    evicted: u64,
    pub(crate) sampler: wgpu::Sampler,
    pub(crate) repeat_samplers: image_repeat::Repeats<wgpu::Sampler>,
    /// Nearest filtering, for baked gradients (SCROLL-LAG-2 A2b).
    nearest_sampler: wgpu::Sampler,
    pub(crate) bind_group_layout: wgpu::BindGroupLayout,
}

impl TextureCache {
    /// Create a new texture cache.
    pub fn new(device: &wgpu::Device, bind_group_layout: wgpu::BindGroupLayout) -> Self {
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let nearest_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        Self {
            textures: HashMap::new(),
            total_bytes: 0,
            access_tick: 0,
            evicted: 0,
            sampler,
            repeat_samplers: Default::default(),
            nearest_sampler,
            bind_group_layout,
        }
    }

    /// Total estimated VRAM currently held by cached textures.
    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    fn evict_if_over_budget(&mut self, protect_key: &str) {
        while self.total_bytes > TEXTURE_CACHE_MAX_BYTES && self.textures.len() > 1 {
            let victim = self
                .textures
                .iter()
                .filter(|(k, _)| k.as_str() != protect_key)
                .min_by_key(|(_, t)| t.last_used)
                .map(|(k, _)| k.clone());
            let Some(old_key) = victim else { break };
            if let Some(removed) = self.textures.remove(&old_key) {
                self.evicted += 1;
                self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
            }
        }
    }

    /// Insert an externally created premultiplied RGBA texture (e.g. GPU canvas) into the cache.
    pub(crate) fn insert_premultiplied(
        &mut self,
        key: String,
        texture: wgpu::Texture,
        view: wgpu::TextureView,
        bind_group: wgpu::BindGroup,
        width: u32,
        height: u32,
    ) {
        self.access_tick = self.access_tick.wrapping_add(1);
        let tick = self.access_tick;
        self.insert_entry(
            key,
            CachedTexture {
                texture,
                view,
                bind_group,
                width,
                height,
                bytes: (width as usize) * (height as usize) * 4,
                last_used: tick,
                format: wgpu::TextureFormat::Rgba8Unorm,
                premultiplied: true,
                repeat_groups: Default::default(),
            },
        );
    }

    fn insert_entry(&mut self, key: String, entry: CachedTexture) {
        if let Some(old) = self.textures.insert(key.clone(), entry) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
        if let Some(cur) = self.textures.get(&key) {
            self.total_bytes = self.total_bytes.saturating_add(cur.bytes);
        }
        self.evict_if_over_budget(&key);
    }

    /// Put `data` under `key` sampled nearest (a baked gradient tile, at most the device's
    /// texture side): written into the texture already there when the size is the same, else a
    /// new texture.
    pub(crate) fn put_nearest(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: &str,
        width: u32,
        height: u32,
        data: &[u8],
    ) {
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let same = self.textures.get(key).is_some_and(|t| t.width == width && t.height == height);
        if !same {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(key),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.nearest_sampler) },
                ],
                label: Some("gradient_bind_group"),
            });
            self.access_tick = self.access_tick.wrapping_add(1);
            let tick = self.access_tick;
            self.insert_entry(
                key.to_string(),
                CachedTexture {
                    texture,
                    view,
                    bind_group,
                    width,
                    height,
                    bytes: (width as usize) * (height as usize) * 4,
                    last_used: tick,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    premultiplied: false,
                    repeat_groups: Default::default(),
                },
            );
        } else if let Some(entry) = self.textures.get_mut(key) {
            self.access_tick = self.access_tick.wrapping_add(1);
            entry.last_used = self.access_tick;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.textures[key].texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * width), rows_per_image: Some(height) },
            size,
        );
    }

    /// Get or create a texture from RGBA data.
    pub fn get_or_create(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: &str,
        width: u32,
        height: u32,
        data: &[u8],
    ) -> &CachedTexture {
        if !self.textures.contains_key(key) {
            let limit = device.limits().max_texture_dimension_2d;
            let scaled;
            let (tex_w, tex_h, data) = if width > limit || height > limit {
                let (w, h, px) = downscale_rgba_to_fit(width, height, data, limit);
                scaled = px;
                (w, h, scaled.as_slice())
            } else {
                (width, height, data)
            };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(key),
                size: wgpu::Extent3d {
                    width: tex_w,
                    height: tex_h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });

            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * tex_w),
                    rows_per_image: Some(tex_h),
                },
                wgpu::Extent3d {
                    width: tex_w,
                    height: tex_h,
                    depth_or_array_layers: 1,
                },
            );

            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
                label: Some(&format!("{}_bind_group", key)),
            });

            self.access_tick = self.access_tick.wrapping_add(1);
            let tick = self.access_tick;
            self.insert_entry(
                key.to_string(),
                CachedTexture {
                    texture,
                    view,
                    bind_group,
                    width,
                    height,
                    bytes: (tex_w as usize) * (tex_h as usize) * 4,
                    last_used: tick,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    premultiplied: false,
                    repeat_groups: Default::default(),
                },
            );
        } else if let Some(entry) = self.textures.get_mut(key) {
            self.access_tick = self.access_tick.wrapping_add(1);
            entry.last_used = self.access_tick;
        }

        self.textures.get(key).unwrap()
    }

    /// Replace pixels under `key` using `format` (`Rgba8Unorm` or `Bgra8Unorm` for zero-swizzle
    /// macOS video). Reuses the existing GPU texture & bind group when size and format match.
    pub fn update_with_format(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: &str,
        width: u32,
        height: u32,
        data: &[u8],
        format: wgpu::TextureFormat,
    ) {
        let same = self.textures.get(key).is_some_and(|t| {
            t.format == format && t.width == width && t.height == height && {
                let size = t.texture.size();
                size.width == width && size.height == height
            }
        });
        if !same {
            self.remove(key);
            if format == wgpu::TextureFormat::Rgba8Unorm {
                self.get_or_create(device, queue, key, width, height, data);
                return;
            }
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(key),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * width),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            );
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                ],
                label: Some("video_bgra_bind_group"),
            });
            self.access_tick = self.access_tick.wrapping_add(1);
            let tick = self.access_tick;
            self.insert_entry(
                key.to_string(),
                CachedTexture {
                    texture,
                    view,
                    bind_group,
                    width,
                    height,
                    bytes: (width as usize) * (height as usize) * 4,
                    last_used: tick,
                    format,
                    premultiplied: false,
                    repeat_groups: Default::default(),
                },
            );
            return;
        }
        self.access_tick = self.access_tick.wrapping_add(1);
        let tick = self.access_tick;
        if let Some(entry) = self.textures.get_mut(key) {
            entry.last_used = tick;
        }
        let texture = &self.textures[key].texture;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * width),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Replace the pixels under `key`: written into its texture when the size is the
    /// same (no new texture, no new bind group), else a new texture.
    pub fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        key: &str,
        width: u32,
        height: u32,
        data: &[u8],
    ) {
        self.update_with_format(device, queue, key, width, height, data, wgpu::TextureFormat::Rgba8Unorm);
    }

    pub fn evicted(&self) -> u64 {
        self.evicted
    }

    /// Check if a texture exists.
    pub fn contains(&self, key: &str) -> bool {
        self.textures.contains_key(key)
    }

    /// Get an existing texture.
    pub fn get(&self, key: &str) -> Option<&CachedTexture> {
        self.textures.get(key)
    }

    /// Clear all cached textures.
    pub fn clear(&mut self) {
        self.textures.clear();
        self.total_bytes = 0;
    }

    /// Remove a specific texture.
    pub fn remove(&mut self, key: &str) {
        if let Some(old) = self.textures.remove(key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
    }

    /// Keep only the textures whose key `keep` accepts.
    pub fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.textures.retain(|k, v| {
            let kept = keep(k);
            if !kept {
                self.total_bytes = self.total_bytes.saturating_sub(v.bytes);
            }
            kept
        });
    }
}
