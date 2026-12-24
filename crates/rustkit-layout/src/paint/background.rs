use super::{BackgroundRepeat, BackgroundSize, BorderRadius, DisplayCommand, DisplayList};
use crate::{LayoutBox, Rect};
use rustkit_css::Length;

/// Where each copy of a background image goes: the tiles intersecting
/// `container` for an image of `image_width` x `image_height`, sized by
/// `size`, placed by `position` (0-1 per axis) plus `offset` px and laid
/// out by `repeat`.
/// Tiles are unclipped; the painter clips them to `container`.
///
/// Moved out of the renderer so the raster lane and the engine's SVG
/// splice (a vector background is painted as commands, not a texture)
/// place the same tiles.
pub fn background_tiles(
    container: Rect,
    size: &BackgroundSize,
    position: (f32, f32),
    offset: (f32, f32),
    repeat: BackgroundRepeat,
    image_width: f32,
    image_height: f32,
) -> Vec<Rect> {
    let mut tiles = Vec::new();
    if image_width == 0.0 || image_height == 0.0 {
        return tiles;
    }

    let (bg_width, bg_height) = size.compute_size(container, image_width, image_height);
    if ![bg_width, bg_height].iter().all(|v| v.is_finite() && *v > 0.0) {
        return tiles;
    }

    let mut start_x = container.x + (container.width - bg_width) * position.0 + offset.0;
    let mut start_y = container.y + (container.height - bg_height) * position.1 + offset.1;

    // Adjust size and spacing for space/round modes
    let mut adjusted_bg_width = bg_width;
    let mut adjusted_bg_height = bg_height;
    let mut spacing_x = 0.0_f32;
    let mut spacing_y = 0.0_f32;
    let mut most = (MAX_BACKGROUND_TILES, MAX_BACKGROUND_TILES);

    match repeat {
        BackgroundRepeat::Space => {
            // Calculate how many full images fit
            let fit_count_x = (container.width / bg_width).floor().max(1.0);
            let fit_count_y = (container.height / bg_height).floor().max(1.0);

            // Calculate spacing to evenly distribute
            if fit_count_x > 1.0 {
                let total_image_width = fit_count_x * bg_width;
                let remaining_space_x = container.width - total_image_width;
                spacing_x = remaining_space_x / (fit_count_x - 1.0);
            }

            if fit_count_y > 1.0 {
                let total_image_height = fit_count_y * bg_height;
                let remaining_space_y = container.height - total_image_height;
                spacing_y = remaining_space_y / (fit_count_y - 1.0);
            }

            // Start at container edge for space mode
            start_x = container.x;
            start_y = container.y;
        }
        BackgroundRepeat::Round => {
            // Calculate integer repetitions by rounding
            let repetitions_x = (container.width / bg_width).round().max(1.0);
            let repetitions_y = (container.height / bg_height).round().max(1.0);

            // Scale image to fit exactly
            adjusted_bg_width = container.width / repetitions_x;
            adjusted_bg_height = container.height / repetitions_y;
            most = (repetitions_x as usize, repetitions_y as usize);

            // Start at container edge for round mode
            start_x = container.x;
            start_y = container.y;
        }
        _ => {}
    }

    // Determine tiling based on repeat
    let (tile_x, tile_y) = match repeat {
        BackgroundRepeat::Repeat => (true, true),
        BackgroundRepeat::RepeatX => (true, false),
        BackgroundRepeat::RepeatY => (false, true),
        BackgroundRepeat::NoRepeat => (false, false),
        BackgroundRepeat::Space => (true, true),
        BackgroundRepeat::Round => (true, true),
    };

    if !start_x.is_finite() || !start_y.is_finite() {
        return tiles;
    }
    if !tile_x && !tile_y {
        // Single image - drawn at the calculated position
        tiles.push(Rect {
            x: start_x,
            y: start_y,
            width: adjusted_bg_width,
            height: adjusted_bg_height,
        });
        return tiles;
    }

    // Tiles are placed directly from the visible area.
    let steps = !matches!(repeat, BackgroundRepeat::Space | BackgroundRepeat::Round);
    let (x0, step_x, columns) =
        tile_run(start_x, adjusted_bg_width, spacing_x, tile_x, steps, container.x, container.width);
    let (y0, step_y, rows) =
        tile_run(start_y, adjusted_bg_height, spacing_y, tile_y, steps, container.y, container.height);
    let (columns, rows) = (columns.min(most.0), rows.min(most.1));
    let (right, bottom) = (container.x + container.width, container.y + container.height);
    for row in 0..rows.min(MAX_BACKGROUND_TILES / columns.max(1) + 2) {
        for column in 0..columns {
            let tile = Rect::new(
                x0 + column as f32 * step_x,
                y0 + row as f32 * step_y,
                adjusted_bg_width,
                adjusted_bg_height,
            );
            // Only tiles visible within the container
            if tile.x + tile.width > container.x
                && tile.y + tile.height > container.y
                && tile.x < right
                && tile.y < bottom
            {
                tiles.push(tile);
                if tiles.len() == MAX_BACKGROUND_TILES {
                    return tiles;
                }
            }
        }
    }
    tiles
}

/// The most tiles one background layer paints, row by row from the top.
pub const MAX_BACKGROUND_TILES: usize = 10_000;

/// One axis of a tiled background: where its first tile starts, the distance
/// from one tile to the next, and how many reach into the `extent` px that
/// begin at `edge`. An axis that `repeats` in whole `steps` from `start` has
/// its first tile at or just before the edge; a value that is not finite has
/// no tile.
fn tile_run(start: f32, tile: f32, spacing: f32, repeats: bool, steps: bool, edge: f32, extent: f32) -> (f32, f32, usize) {
    let step = tile + spacing;
    let first = if repeats && steps { edge - (edge - start).rem_euclid(tile) } else { start };
    if !(first.is_finite() && step.is_finite() && step > 0.0 && extent.is_finite()) {
        return (0.0, 0.0, 0);
    }
    // `as` holds the count at 0 and at the type's largest value.
    let count = if repeats { ((edge + extent - first) / step).ceil() as usize } else { 1 };
    (first, step, count.min(MAX_BACKGROUND_TILES))
}

impl DisplayList {
    pub(super) fn render_background(&mut self, layout_box: &LayoutBox) {
        let s = &layout_box.style;
        // A transparent border-box background with no layers emits no
        // commands. Other clip modes can still emit a clip pair.
        if s.background_color.a <= 0.0
            && s.background_layers.is_empty()
            && s.background_gradient.is_none()
            && s.background_clip == rustkit_css::BackgroundClip::BorderBox
        {
            return;
        }
        if self.render_masked_background(layout_box) {
            return;
        }
        let d = &layout_box.dimensions;
        let border_rect = d.border_box();

        // Get font size for relative length calculations
        let font_size = match s.font_size {
            Length::Px(px) => px,
            _ => 16.0,
        };
        // Use actual root font size for rem unit calculations
        let root_font_size = self.root_font_size;

        // Calculate border radius once (used for both solid color and gradient clipping)
        let radius = self.border_radius_px(layout_box);

        // Calculate the clipped rect based on background-clip property
        let clip_rect = match s.background_clip {
            rustkit_css::BackgroundClip::BorderBox => border_rect,
            rustkit_css::BackgroundClip::PaddingBox => {
                // Clip to padding box (inside borders)
                Rect::new(
                    border_rect.x + d.border.left,
                    border_rect.y + d.border.top,
                    border_rect.width - d.border.left - d.border_with_gutter().right,
                    border_rect.height - d.border.top - d.border_with_gutter().bottom,
                )
            }
            rustkit_css::BackgroundClip::ContentBox => {
                // Clip to content box (inside padding)
                Rect::new(
                    border_rect.x + d.border.left + d.padding.left,
                    border_rect.y + d.border.top + d.padding.top,
                    border_rect.width
                        - d.border.left
                        - d.border_with_gutter().right
                        - d.padding.left
                        - d.padding.right,
                    border_rect.height
                        - d.border.top
                        - d.border_with_gutter().bottom
                        - d.padding.top
                        - d.padding.bottom,
                )
            }
            rustkit_css::BackgroundClip::Text => {
                // background-clip:text — the background shows ONLY through
                // glyph shapes (render_text emits GradientText for that).
                // Falling through here painted the full-box background as a
                // slab behind the text (about's hero: a giant cyan bar where
                // Chrome shows thin gradient letterforms).
                return;
            }
        };

        // Only proceed if clip_rect has positive dimensions
        if clip_rect.width <= 0.0 || clip_rect.height <= 0.0 {
            return;
        }

        // Apply clipping if not border-box (the default)
        let needs_clip = !matches!(s.background_clip, rustkit_css::BackgroundClip::BorderBox);
        if needs_clip {
            self.commands.push(DisplayCommand::PushClip(clip_rect));
        }

        // Use clip_rect for painting (not border_rect) to ensure proper bounds
        let paint_rect = clip_rect;

        // Step 1: Paint solid background color FIRST (bottom layer)
        // This must be painted even if there's a gradient, as the gradient may be semi-transparent
        let color = s.background_color;
        if color.a > 0.0 {
            if let Some(node) = layout_box.node_id {
                self.backgrounds.record(node, self.commands.len());
            }
            if radius.is_zero() || needs_clip {
                // When clipping, use solid rect within the clipped area
                self.commands
                    .push(DisplayCommand::SolidColor(color, paint_rect));
            } else {
                self.commands.push(DisplayCommand::RoundedRect {
                    color,
                    rect: paint_rect,
                    radius,
                });
            }
        }

        // Step 2: Paint background layers (bottom-to-top, index 0 is bottommost)
        // This is the new multi-layer background support
        if !s.background_layers.is_empty() {
            for layer in &s.background_layers {
                self.render_background_layer(layer, paint_rect, font_size, root_font_size, radius);
            }
        } else if let Some(gradient) = &s.background_gradient {
            // Fallback to legacy single gradient for backwards compatibility
            self.render_gradient(gradient, paint_rect, radius);
        }

        // Pop the clip if we pushed one
        if needs_clip {
            self.commands.push(DisplayCommand::PopClip);
        }
    }

    /// CSS Masking 1 §6: a box with a mask image paints its background
    /// colour through each `url()` mask layer, one `MaskedColor` per layer,
    /// bottom layer first. Painting the same colour through each layer in
    /// turn, source-over, is the `add` composite of the layers' alphas, the
    /// initial `mask-composite`.
    ///
    /// Returns false, painting nothing, when the box has no `url()` mask
    /// layer; the ordinary background then paints, unmasked, as before.
    /// Also false when the box has a background image: only a colour is
    /// painted through a mask so far, and an image would otherwise vanish.
    ///
    /// Not masked yet (stated, not hidden): borders, shadows, text and
    /// descendants of a masked box, gradient mask layers and `url(#id)`
    /// references to an SVG `<mask>` element; `mask-mode: luminance`.
    fn render_masked_background(&mut self, layout_box: &LayoutBox) -> bool {
        let s = &layout_box.style;
        if !s.mask.has_image() || s.background_layers.iter().any(|l| l.has_image()) {
            return false;
        }
        let layers: Vec<rustkit_css::BackgroundLayer> = s
            .mask
            .layers()
            .into_iter()
            .filter(|l| matches!(&l.image, rustkit_css::BackgroundImage::Url(u) if !u.starts_with('#')))
            .collect();
        if layers.is_empty() {
            return false;
        }
        let color = s.background_color;
        if color.a <= 0.0 {
            return true;
        }
        let d = &layout_box.dimensions;
        let content = d.content;
        let padding = d.padding_box();
        let border = d.border_box();
        for layer in &layers {
            let rustkit_css::BackgroundImage::Url(url) = &layer.image else {
                continue;
            };
            let origin = match layer.origin {
                rustkit_css::BackgroundOrigin::BorderBox => border,
                rustkit_css::BackgroundOrigin::PaddingBox => padding,
                rustkit_css::BackgroundOrigin::ContentBox => content,
            };
            let clip = match layer.clip {
                rustkit_css::BackgroundClip::PaddingBox => padding,
                rustkit_css::BackgroundClip::ContentBox => content,
                _ => border,
            };
            if clip.width <= 0.0 || clip.height <= 0.0 || origin.width <= 0.0 || origin.height <= 0.0 {
                continue;
            }
            let clipped = (clip.x, clip.y, clip.width, clip.height)
                != (origin.x, origin.y, origin.width, origin.height);
            if clipped {
                self.commands.push(DisplayCommand::PushClip(clip));
            }
            let size = self.convert_background_size(&layer.size, origin);
            let (position, offset) = self.convert_background_position(&layer.position);
            let repeat = self.convert_background_repeat(layer.repeat);
            self.backgrounds.has_resources = true;
            self.commands.push(DisplayCommand::MaskedColor {
                color,
                url: url.clone(),
                rect: origin,
                size,
                position,
                offset,
                repeat,
            });
            if clipped {
                self.commands.push(DisplayCommand::PopClip);
            }
        }
        true
    }

    /// Render a single background layer.
    fn render_background_layer(
        &mut self,
        layer: &rustkit_css::BackgroundLayer,
        container: Rect,
        _font_size: f32,
        _root_font_size: f32,
        border_radius: BorderRadius,
    ) {
        match &layer.image {
            rustkit_css::BackgroundImage::None => {
                // No image, nothing to render
            }
            rustkit_css::BackgroundImage::Gradient(gradient) => {
                // Calculate the positioned rect for this gradient based on size/position
                let positioned_rect = self.calculate_background_rect(
                    container,
                    &layer.size,
                    &layer.position,
                    container.width, // For gradients, use container size as "intrinsic" size
                    container.height,
                );

                // The background painting area is the CONTAINER, always.
                // `background-size: 400% 400%` scales the gradient IMAGE, not
                // where it may paint — Chrome shows a 4x-zoomed slice inside
                // the box. Without this clip the oversized rect painted in
                // full: square-cornered, covering the neighbouring grid cards
                // (the gradient-backgrounds "-45deg Rainbow" card, 14.44% of
                // that parity case). The old comment claimed the viewport
                // would clip it; the viewport clips at the VIEWPORT, which is
                // exactly how far the bleed reached. Tile edges in the repeat
                // arms had the same leak — tiles were intersect-tested against
                // the container but each intersecting tile painted full-size.
                // One clip closes every path.
                //
                // The clip carries the box's radius. A plain `PushClip` cuts
                // the oversized rect to a SQUARE container, so a scaled
                // gradient under `border-radius` paints its own fill into the
                // corner notches — the part of the border box the arc cuts
                // away, where Chrome shows what is behind. That is P1's named
                // residual, and Gate B reports it as `missing_clip`:
                // gradient-backgrounds' `.linear-6` (`background-size: 400%
                // 400%`, `border-radius: 16px`) auto-failed on three corners,
                // 36 notch px, on the macOS board of 2026-09-08 — the first
                // board on which the element's geometry was exact enough for
                // the discrete detector to be allowed to speak about it.
                //
                // The unscaled path needs no clip and keeps its rounding via
                // `border_radius` on the gradient rect itself; this is the
                // same radius, applied to the container the scaled rect is
                // being cut to.
                //
                // Limit, stated: `border_radius` is the border-box radius. On
                // a `background-clip` of padding-box or content-box the
                // container is inset and the exact answer is the inner
                // radius, which nothing on this path computes — the solid
                // fill above drops the radius entirely in that case. This
                // change makes the scaled gradient agree with the unscaled
                // one; it does not close the inner-radius gap.
                let tiles = match layer.repeat {
                    rustkit_css::BackgroundRepeat::Repeat
                    | rustkit_css::BackgroundRepeat::RepeatX
                    | rustkit_css::BackgroundRepeat::RepeatY => {
                        let (width, height) = (positioned_rect.width.max(1.0), positioned_rect.height.max(1.0));
                        background_tiles(
                            container,
                            &BackgroundSize::Explicit { width: Some(width), height: Some(height) },
                            (0.0, 0.0),
                            (positioned_rect.x - container.x, positioned_rect.y - container.y),
                            self.convert_background_repeat(layer.repeat),
                            width,
                            height,
                        )
                    }
                    // For now, `space` and `round` paint one tile.
                    // TODO: Implement proper spacing/scaling
                    rustkit_css::BackgroundRepeat::NoRepeat
                    | rustkit_css::BackgroundRepeat::Space
                    | rustkit_css::BackgroundRepeat::Round => vec![positioned_rect],
                };
                // One tile keeps the box's radius; several are cut by it.
                let several = tiles.len() > 1;
                let outside = |t: &Rect| {
                    t.x < container.x
                        || t.y < container.y
                        || t.x + t.width > container.x + container.width
                        || t.y + t.height > container.y + container.height
                };
                let needs_clip = tiles.iter().any(outside) || (several && !border_radius.is_zero());
                if needs_clip {
                    if border_radius.is_zero() {
                        self.commands.push(DisplayCommand::PushClip(container));
                    } else {
                        self.commands.push(DisplayCommand::PushClipRounded {
                            rect: container,
                            radius: border_radius,
                        });
                    }
                }

                let radius = if several { BorderRadius::default() } else { border_radius };
                for tile in tiles {
                    self.render_gradient(gradient, tile, radius);
                }

                if needs_clip {
                    self.commands.push(DisplayCommand::PopClip);
                }
            }
            rustkit_css::BackgroundImage::Url(url) => {
                // For URL backgrounds, emit a BackgroundImage command
                // The actual image dimensions would come from the image cache
                // For now, use container size as fallback
                let size = self.convert_background_size(&layer.size, container);
                let (position, offset) = self.convert_background_position(&layer.position);
                let repeat = self.convert_background_repeat(layer.repeat);

                self.backgrounds.has_resources = true;
                self.commands.push(DisplayCommand::BackgroundImage {
                    url: url.clone(),
                    rect: container,
                    size,
                    position,
                    offset,
                    repeat,
                });
            }
        }
    }

    /// Calculate the rect for a background image/gradient based on size and position.
    fn calculate_background_rect(
        &self,
        container: Rect,
        size: &rustkit_css::BackgroundSize,
        position: &rustkit_css::BackgroundPosition,
        intrinsic_width: f32,
        intrinsic_height: f32,
    ) -> Rect {
        // Calculate the background size
        let (bg_width, bg_height) = match size {
            rustkit_css::BackgroundSize::Auto => (intrinsic_width, intrinsic_height),
            rustkit_css::BackgroundSize::Cover => {
                let scale_x = container.width / intrinsic_width;
                let scale_y = container.height / intrinsic_height;
                let scale = scale_x.max(scale_y);
                (intrinsic_width * scale, intrinsic_height * scale)
            }
            rustkit_css::BackgroundSize::Contain => {
                let scale_x = container.width / intrinsic_width;
                let scale_y = container.height / intrinsic_height;
                let scale = scale_x.min(scale_y);
                (intrinsic_width * scale, intrinsic_height * scale)
            }
            rustkit_css::BackgroundSize::Explicit { width, height } => {
                let w = width
                    .map(|v| {
                        if v < 0.0 {
                            container.width * (-v / 100.0)
                        } else {
                            v
                        }
                    })
                    .unwrap_or(intrinsic_width);
                let h = height
                    .map(|v| {
                        if v < 0.0 {
                            container.height * (-v / 100.0)
                        } else {
                            v
                        }
                    })
                    .unwrap_or(intrinsic_height);
                (w, h)
            }
        };

        // Calculate position
        let x = container.x + position.x.to_px(container.width, bg_width);
        let y = container.y + position.y.to_px(container.height, bg_height);

        Rect::new(x, y, bg_width, bg_height)
    }

    /// The tiles of the topmost gradient that `background-clip: text` shows
    /// through the text of a box whose positioning area is `area`, each with
    /// the clip that keeps it to its own part. No clip for one that covers
    /// `area`.
    ///
    /// A tile smaller than `area` is not repeated here yet: the gradient
    /// fills `area`, as with no `background-size`.
    pub(super) fn clip_text_tiles(&self, s: &rustkit_css::ComputedStyle, area: Rect) -> Vec<(Rect, Option<Rect>)> {
        /// Less than this is rounding, not a gap.
        const SLACK: f32 = 0.01;
        /// Glyphs may reach out of the box; only the seams between tiles cut.
        const OUTSIDE: f32 = 100_000.0;
        let whole = vec![(area, None)];
        let is_gradient = |l: &&rustkit_css::BackgroundLayer| matches!(l.image, rustkit_css::BackgroundImage::Gradient(_));
        let Some(layer) = s.background_layers.iter().rev().find(is_gradient) else {
            return whole;
        };
        let placed = self.calculate_background_rect(area, &layer.size, &layer.position, area.width, area.height);
        if placed.width < area.width - SLACK || placed.height < area.height - SLACK {
            return whole;
        }
        let mut tiles = background_tiles(
            area,
            &BackgroundSize::Explicit { width: Some(placed.width), height: Some(placed.height) },
            (0.0, 0.0),
            (placed.x - area.x, placed.y - area.y),
            self.convert_background_repeat(layer.repeat),
            placed.width,
            placed.height,
        );
        let (right, bottom) = (area.x + area.width, area.y + area.height);
        if tiles.len() > 1 {
            tiles.retain(|t| {
                t.x + t.width > area.x + SLACK
                    && t.x < right - SLACK
                    && t.y + t.height > area.y + SLACK
                    && t.y < bottom - SLACK
            });
        }
        if tiles.is_empty() {
            return whole;
        }
        // Where no tile reaches, nothing shows. A colour or another image
        // under the gradient would, and is not drawn through the text yet, so
        // there the outer tiles run on and the text stays.
        let alone = s.background_color.a <= 0.0 && s.background_layers.iter().filter(|l| l.has_image()).count() == 1;
        let ends = |t: &Rect| [t.x, t.y, -(t.x + t.width), -(t.y + t.height)];
        let edges = [area.x, area.y, -right, -bottom];
        let outermost = tiles.iter().map(ends).fold([f32::INFINITY; 4], |a, b| std::array::from_fn(|i| a[i].min(b[i])));
        tiles
            .iter()
            .map(|t| {
                let end = ends(t);
                let cut: [bool; 4] =
                    std::array::from_fn(|i| end[i] > edges[i] + SLACK && (alone || end[i] > outermost[i] + SLACK));
                let [x0, y0, x1, y1]: [f32; 4] = std::array::from_fn(|i| if cut[i] { end[i] } else { edges[i] - OUTSIDE });
                let clip = Rect::new(x0, y0, (-x1 - x0).max(0.0), (-y1 - y0).max(0.0));
                (*t, cut.contains(&true).then_some(clip))
            })
            .collect()
    }

    /// Render a gradient to a rect with optional border-radius clipping.
    pub(super) fn render_gradient(
        &mut self,
        gradient: &rustkit_css::Gradient,
        rect: Rect,
        border_radius: BorderRadius,
    ) {
        match gradient {
            rustkit_css::Gradient::Linear(linear) => {
                self.commands.push(DisplayCommand::LinearGradient {
                    rect,
                    direction: linear.direction,
                    stops: linear.stops.clone(),
                    repeating: linear.repeating,
                    border_radius,
                });
            }
            rustkit_css::Gradient::Radial(radial) => {
                self.commands.push(DisplayCommand::RadialGradient {
                    rect,
                    shape: radial.shape,
                    size: radial.size,
                    center: radial.center,
                    stops: radial.stops.clone(),
                    repeating: radial.repeating,
                    border_radius,
                });
            }
            rustkit_css::Gradient::Conic(conic) => {
                self.commands.push(DisplayCommand::ConicGradient {
                    rect,
                    from_angle: conic.from_angle,
                    center: conic.center,
                    stops: conic.stops.clone(),
                    repeating: conic.repeating,
                    border_radius,
                });
            }
        }
    }

    /// Convert rustkit_css::BackgroundSize to layout BackgroundSize.
    ///
    /// A percentage rides the css `Explicit` variant as a negative value
    /// and is resolved here against `container`, as
    /// `calculate_background_rect` does for gradients: the painter knows
    /// only px.
    fn convert_background_size(&self, size: &rustkit_css::BackgroundSize, container: Rect) -> BackgroundSize {
        let resolve = |v: f32, extent: f32| if v < 0.0 { extent * (-v / 100.0) } else { v };
        match size {
            rustkit_css::BackgroundSize::Auto => BackgroundSize::Auto,
            rustkit_css::BackgroundSize::Cover => BackgroundSize::Cover,
            rustkit_css::BackgroundSize::Contain => BackgroundSize::Contain,
            rustkit_css::BackgroundSize::Explicit { width, height } => BackgroundSize::Explicit {
                width: width.map(|w| resolve(w, container.width)),
                height: height.map(|h| resolve(h, container.height)),
            },
        }
    }

    /// Convert rustkit_css::BackgroundPosition to the command's
    /// `(position, offset)`: a percentage is the 0-1 position with no
    /// offset, a length is position 0 with that many px of offset, and a
    /// far-edge offset or `calc()` is both.
    fn convert_background_position(&self, pos: &rustkit_css::BackgroundPosition) -> ((f32, f32), (f32, f32)) {
        let axis = |v: &rustkit_css::BackgroundPositionValue| match v {
            rustkit_css::BackgroundPositionValue::Percent(p) => (*p, 0.0),
            rustkit_css::BackgroundPositionValue::Px(px) => (0.0, *px),
            rustkit_css::BackgroundPositionValue::Calc { percent, px } => (*percent, *px),
        };
        let (x, offset_x) = axis(&pos.x);
        let (y, offset_y) = axis(&pos.y);
        ((x, y), (offset_x, offset_y))
    }

    /// Convert rustkit_css::BackgroundRepeat to layout BackgroundRepeat.
    fn convert_background_repeat(&self, repeat: rustkit_css::BackgroundRepeat) -> BackgroundRepeat {
        match repeat {
            rustkit_css::BackgroundRepeat::Repeat => BackgroundRepeat::Repeat,
            rustkit_css::BackgroundRepeat::RepeatX => BackgroundRepeat::RepeatX,
            rustkit_css::BackgroundRepeat::RepeatY => BackgroundRepeat::RepeatY,
            rustkit_css::BackgroundRepeat::NoRepeat => BackgroundRepeat::NoRepeat,
            rustkit_css::BackgroundRepeat::Space => BackgroundRepeat::Space,
            rustkit_css::BackgroundRepeat::Round => BackgroundRepeat::Round,
        }
    }
}
