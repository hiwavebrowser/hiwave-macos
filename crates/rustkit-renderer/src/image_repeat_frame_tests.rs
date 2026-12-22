//! Repeating backgrounds and masks drawn as one wrapped quad (IMAGE-REPEAT).
//!
//! A `background-repeat: repeat` image used to become one quad per tile (a 2x2 image over 720x480 was
//! 86,400 quads, 345,600 vertices, 11.7 ms of CPU to prepare). It is one quad now, with a wrapping sampler.
//! These tests draw whole frames and read them back: the quad count is a counter (wall-clock is not asserted),
//! and the pixels are held to a CPU model of the tiling, so a change of the placement or of the sampler shows.
//!
//! Run by the renderer suite (`cargo test -p rustkit-renderer --lib`). The GPU tests skip, loudly, where no
//! adapter exists.

use super::*;

const VIEW_W: u32 = 360;
const VIEW_H: u32 = 240;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
const WHITE: [u8; 3] = [255, 255, 255];

struct Gpu {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
}

fn gpu() -> Option<Gpu> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor { backends: wgpu::Backends::all(), ..Default::default() });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))?;
    let (device, queue) = pollster::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("image repeat test device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::Performance,
        },
        None,
    ))
    .ok()?;
    Some(Gpu { device: Arc::new(device), queue: Arc::new(queue) })
}

/// A `w` x `h` opaque image whose every texel differs.
fn image(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [(30 + x * 37) as u8, (20 + y * 61) as u8, ((x * y * 17 + 90) % 256) as u8, 255]
        })
        .collect()
}

/// Draw `list` on a fresh renderer after `setup` uploaded the images: the frame (BGRA) and its stats.
fn draw(gpu: &Gpu, setup: impl FnOnce(&mut Renderer), list: &[DisplayCommand]) -> (Vec<u8>, FrameStats) {
    let mut r = Renderer::new(gpu.device.clone(), gpu.queue.clone(), FORMAT).expect("renderer");
    r.set_viewport_size(VIEW_W, VIEW_H);
    setup(&mut r);
    let (texture, view) = screenshot::create_offscreen_target(&gpu.device, VIEW_W, VIEW_H, FORMAT);
    r.execute(list, &view).expect("execute");
    let stats = r.last_frame_stats();
    let readback = screenshot::GpuReadbackBuffer::new(&gpu.device, VIEW_W, VIEW_H);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    readback.copy_from_texture(&mut encoder, &texture);
    gpu.queue.submit(std::iter::once(encoder.finish()));
    (readback.read_data_sync(&gpu.device).expect("readback"), stats)
}

fn rgb_at(frame: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * VIEW_W + x) * 4) as usize;
    [frame[i + 2], frame[i + 1], frame[i]]
}

fn page() -> DisplayCommand {
    DisplayCommand::SolidColor(Color::new(255, 255, 255, 1.0), Rect::new(0.0, 0.0, VIEW_W as f32, VIEW_H as f32))
}

fn texel(img: &[u8], w: u32, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * w + x) * 4) as usize;
    [img[i], img[i + 1], img[i + 2]]
}

fn background(rect: Rect, size: BackgroundSize, position: (f32, f32), offset: (f32, f32), repeat: BackgroundRepeat) -> DisplayCommand {
    DisplayCommand::BackgroundImage { url: "tile.png".into(), rect, size, position, offset, repeat }
}

fn px(width: f32, height: f32) -> BackgroundSize {
    BackgroundSize::Explicit { width: Some(width), height: Some(height) }
}

/// The counter this change exists for: a repeating background is one quad however many tiles it has.
#[test]
fn a_repeating_background_is_one_quad_not_one_per_tile() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let tile = image(2, 2);
    let area = Rect::new(0.0, 0.0, VIEW_W as f32, VIEW_H as f32);
    for (name, repeat, expected_tiles) in [
        ("repeat", BackgroundRepeat::Repeat, 180 * 120),
        ("repeat-x", BackgroundRepeat::RepeatX, 180),
        ("repeat-y", BackgroundRepeat::RepeatY, 120),
        ("round", BackgroundRepeat::Round, 180 * 120),
    ] {
        let list = vec![page(), background(area, BackgroundSize::Auto, (0.0, 0.0), (0.0, 0.0), repeat)];
        let (_, stats) = draw(&gpu, |r| r.upload_image("tile.png", 2, 2, &tile).unwrap(), &list);
        eprintln!("{name}: {} quads, {} draws, {} bytes uploaded for {expected_tiles} tiles", stats.quads, stats.draws, stats.bytes_uploaded);
        assert!(stats.quads <= 2, "{name}: the page and one background quad, not {} (one per tile was {expected_tiles})", stats.quads);
        assert!(stats.draws <= 3, "{name}: {} draws", stats.draws);
    }
    // Fractional gaps and the partial tiles along the edges still cost one image quad.
    let gapped = Rect::new(0.0, 0.0, VIEW_W as f32 - 1.0, VIEW_H as f32 - 1.0);
    let list = vec![page(), background(gapped, px(3.0, 2.5), (0.0, 0.0), (0.0, 0.0), BackgroundRepeat::Space)];
    let (_, stats) = draw(&gpu, |r| r.upload_image("tile.png", 2, 2, &tile).unwrap(), &list);
    eprintln!("space: {} quads, {} draws, {} bytes uploaded", stats.quads, stats.draws, stats.bytes_uploaded);
    assert_eq!(stats.quads, 2, "page and spaced image");
}

/// Chrome 159 samples for a 4×4 PNG, on white. Anchor the fractional
/// gaps, an interior and an intersection where neither tile is opaque.
#[test]
fn space_filters_the_transparent_padding_and_keeps_different_periods_separate() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let r = [224, 24, 33, 255];
    let g = [19, 210, 67, 255];
    let b = [32, 88, 226, 255];
    let y = [243, 225, 21, 255];
    let tile = [r, g, b, y, g, b, y, r, y, r, g, b, b, y, r, g].concat();
    let spaced = |x, w, tile| {
        background(Rect::new(x, 0.0, w, 77.0), px(tile, tile), (0.5, 0.5), (-3.0, 7.0), BackgroundRepeat::Space)
    };
    let list = [page(), spaced(0.0, 117.0, 14.0), spaced(120.0, 114.0, 13.0)];
    let (frame, stats) = draw(&gpu, |r| r.upload_image("tile.png", 4, 4, &tile).unwrap(), &list);
    for (x, y, expected) in [
        (7, 8, [102, 146, 58]),
        (14, 0, [243, 181, 143]),
        (9, 14, [242, 222, 218]),
        (14, 15, [252, 237, 227]),
        (120 + 14, 0, [237, 121, 126]),
        (120 + 9, 14, WHITE),
        (120 + 87, 54, [131, 217, 44]),
    ] {
        let got = rgb_at(&frame, x, y);
        assert!(got.iter().zip(expected).all(|(&a, b)| a.abs_diff(b) <= 3), "({x},{y}): {got:?} vs {expected:?}");
    }
    assert_eq!(stats.quads, 3);
}

/// Chrome 159, a 2×2 PNG with opaque red, transparent black and half-alpha black.
/// Premultiplying after the source filter produces dark fringes where red fades.
#[test]
fn space_filters_premultiplied_color_and_positions_a_centered_single_row() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let tile = [224, 24, 33, 255, 0, 0, 0, 0, 0, 0, 0, 128, 224, 24, 33, 255];
    let spaced = |x, h| {
        background(Rect::new(x, 0.0, 117.0, 77.0), px(14.0, h), (0.5, 0.5), (0.0, 0.0), BackgroundRepeat::Space)
    };
    let list = [page(), spaced(0.0, 14.0), spaced(120.0, 50.0)];
    let (frame, _) = draw(&gpu, |r| r.upload_image("tile.png", 2, 2, &tile).unwrap(), &list);
    for (x, y, expected) in [
        (7, 7, [208, 106, 111]),
        (14, 14, [246, 232, 232]),
        (120 + 5, 13, WHITE),
        (120 + 5, 14, [233, 90, 96]),
        (120 + 53, 35, [235, 154, 158]),
        (120 + 35, 63, [163, 89, 93]),
        (120 + 35, 64, WHITE),
    ] {
        let got = rgb_at(&frame, x, y);
        assert!(got.iter().zip(expected).all(|(&a, b)| a.abs_diff(b) <= 3), "({x},{y}): {got:?} vs {expected:?}");
    }
}

/// Chrome 159, centered 90x50 single tile and 13x11 gapless tiling.
#[test]
fn scaled_space_filters_alpha_before_blending_even_without_gaps() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let tile = [224, 24, 33, 255, 0, 0, 0, 0, 0, 0, 0, 128, 224, 24, 33, 255];
    let area = |x, w, h| {
        background(Rect::new(x, 0.0, 117.0, 77.0), px(w, h), (0.5, 0.5), (0.0, 0.0), BackgroundRepeat::Space)
    };
    let list = [page(), area(0.0, 90.0, 50.0), area(120.0, 13.0, 11.0)];
    let (frame, stats) = draw(&gpu, |r| r.upload_image("tile.png", 2, 2, &tile).unwrap(), &list);
    for (x, y, expected) in [
        (13, 14, WHITE),
        (14, 14, [224, 24, 33]),
        (66, 22, [244, 178, 181]),
        (54, 40, [197, 100, 104]),
        (120, 0, [209, 106, 111]),
        (126, 3, [231, 130, 135]),
        (132, 10, [208, 105, 110]),
    ] {
        let got = rgb_at(&frame, x, y);
        assert!(got.iter().zip(expected).all(|(&a, b)| a.abs_diff(b) <= 3), "({x},{y}): {got:?} vs {expected:?}");
    }
    assert_eq!(stats.quads, 3);
}

/// Oversized images keep their fractional crop. Clamp to the visible
/// source rectangle before filtering, including the first half texel.
#[test]
fn a_single_oversized_space_tile_clamps_to_its_crop() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let r = [224, 24, 33, 255u8];
    let g = [19, 210, 67, 255];
    let b = [32, 88, 226, 255];
    let y = [243, 225, 21, 255];
    let tile = [r, g, b, y, g, b, y, r, y, r, g, b, b, y, r, g].concat();
    let area = |x, w, h, p| {
        background(Rect::new(x, 0.0, 117.0, 77.0), px(w, h), (p, p), (0.0, 0.0), BackgroundRepeat::Space)
    };
    let list = [page(), area(0.0, 124.0, 85.0, 1.0), area(120.0, 120.0, 80.0, 0.5)];
    let (frame, _) = draw(&gpu, |renderer| renderer.upload_image("tile.png", 4, 4, &tile).unwrap(), &list);
    for (x, y, expected) in [
        (0, 10, [119, 109, 64]),
        (10, 10, [119, 109, 64]),
        (55, 10, [69, 152, 137]),
        (120, 24, [58, 170, 67]),
        (163, 24, [29, 112, 194]),
        (236, 24, [226, 70, 32]),
    ] {
        let got = rgb_at(&frame, x, y);
        assert!(got.iter().zip(expected).all(|(&a, b)| a.abs_diff(b) <= 3), "({x},{y}): {got:?} vs {expected:?}");
    }
}

#[test]
fn a_spaced_mask_clamps_the_single_tile_axis_and_filters_alpha_in_the_gap() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let list = [
        page(),
        DisplayCommand::PushClip(Rect::new(5.0, 6.0, 105.0, 40.0)),
        DisplayCommand::MaskedColor {
            color: Color::new(10, 120, 200, 0.75),
            url: "mask.png".into(),
            rect: Rect::new(0.0, 0.0, 117.0, 77.0),
            size: px(95.0, 14.0),
            position: (0.5, 1.0),
            offset: (0.0, -3.0),
            repeat: BackgroundRepeat::Space,
        },
        DisplayCommand::PopClip,
    ];
    let (frame, stats) = draw(&gpu, |r| r.upload_mask_image("mask.png", 1, 1, &[0, 0, 0, 128]).unwrap(), &list);
    // 5 copies separated by 1.75 px. At y=31.5 the second transparent
    // gap ends at the pixel centre, so the filtered coverage is 1/2.
    for (x, y, expected) in [
        (10, 7, WHITE),
        (11, 5, WHITE),
        (11, 7, [163, 204, 234]),
        (20, 14, [239, 246, 251]),
        (105, 31, [209, 230, 245]),
        (106, 31, WHITE),
    ] {
        let got = rgb_at(&frame, x, y);
        assert!(got.iter().zip(expected).all(|(&a, b)| a.abs_diff(b) <= 2), "({x},{y}): {got:?} vs {expected:?}");
    }
    assert_eq!(stats.quads, 2);
}

/// When both axes fit exactly, `space` ignores position and filters across tile boundaries.
#[test]
fn space_without_gaps_wraps_the_background_and_its_clipped_mask_once() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let tile = image(4, 4);
    let area = Rect::new(0.0, 0.0, VIEW_W as f32, VIEW_H as f32);
    let list = |repeat, offset| {
        vec![
            page(),
            background(area, px(12.0, 8.0), (0.0, 0.0), offset, repeat),
            DisplayCommand::PushClip(Rect::new(13.0, 6.0, 65.0, 30.0)),
            DisplayCommand::MaskedColor {
                color: Color::new(10, 120, 200, 1.0),
                url: "mask.png".into(),
                rect: area,
                size: px(12.0, 8.0),
                position: (0.0, 0.0),
                offset,
                repeat,
            },
            DisplayCommand::PopClip,
        ]
    };
    let mask: Vec<u8> = (0..16).flat_map(|i| [0, 0, 0, if i % 4 == 0 { 255 } else { 0 }]).collect();
    let upload = |r: &mut Renderer| {
        r.upload_image("tile.png", 4, 4, &tile).unwrap();
        r.upload_mask_image("mask.png", 4, 4, &mask).unwrap();
    };
    let (expected, _) = draw(&gpu, upload, &list(BackgroundRepeat::Repeat, (0.0, 0.0)));
    let (got, stats) = draw(&gpu, upload, &list(BackgroundRepeat::Space, (-3.25, 5.5)));
    assert!(stats.quads <= 3, "{} quads for page, background and mask", stats.quads);
    assert!(got == expected, "gapless space and zero-offset repeat differ");
}

/// At natural size and whole-pixel offsets no filtering shows: every pixel is the texel the CSS tiling puts
/// there, exactly. Positions that start a tile left of, inside and right of the box, in both axes.
#[test]
fn repeat_places_every_pixel_where_the_tiling_puts_it() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let (w, h) = (6u32, 4u32);
    let tile = image(w, h);
    let rect = Rect::new(20.0, 30.0, 120.0, 80.0);
    for (repeat, offset) in [
        (BackgroundRepeat::Repeat, (0.0, 0.0)),
        (BackgroundRepeat::Repeat, (10.0, 7.0)),
        (BackgroundRepeat::Repeat, (-3.0, -2.0)),
        (BackgroundRepeat::Repeat, (500.0, -999.0)),
        (BackgroundRepeat::RepeatX, (4.0, 30.0)),
        (BackgroundRepeat::RepeatY, (20.0, 5.0)),
        (BackgroundRepeat::NoRepeat, (9.0, 11.0)),
    ] {
        let list = vec![page(), background(rect, BackgroundSize::Auto, (0.0, 0.0), offset, repeat)];
        let (frame, _) = draw(&gpu, |r| r.upload_image("tile.png", w, h, &tile).unwrap(), &list);
        for y in 0..VIEW_H {
            for x in 0..VIEW_W {
                let inside = (x as f32) >= rect.x && (x as f32) < rect.x + rect.width && (y as f32) >= rect.y && (y as f32) < rect.y + rect.height;
                let (lx, ly) = (x as f32 - rect.x - offset.0, y as f32 - rect.y - offset.1);
                let (tx, ty) = (lx.rem_euclid(w as f32) as u32, ly.rem_euclid(h as f32) as u32);
                let paints = inside
                    && match repeat {
                        BackgroundRepeat::Repeat => true,
                        BackgroundRepeat::RepeatX => ly >= 0.0 && ly < h as f32,
                        BackgroundRepeat::RepeatY => lx >= 0.0 && lx < w as f32,
                        _ => lx >= 0.0 && lx < w as f32 && ly >= 0.0 && ly < h as f32,
                    };
                let want = if paints { texel(&tile, w, tx, ty) } else { WHITE };
                assert_eq!(rgb_at(&frame, x, y), want, "{repeat:?} offset {offset:?} at ({x}, {y})");
            }
        }
    }
}

/// A clip cuts the one wrapped quad exactly as it cut the tiles: nothing outside, the same pixels inside.
#[test]
fn a_clip_cuts_a_repeating_background_where_it_cut_the_tiles() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let (w, h) = (6u32, 4u32);
    let tile = image(w, h);
    let rect = Rect::new(20.0, 30.0, 200.0, 120.0);
    let clip = Rect::new(47.0, 41.0, 83.0, 55.0);
    let offset = (3.0, 1.0);
    let list = vec![
        page(),
        DisplayCommand::PushClip(clip),
        background(rect, BackgroundSize::Auto, (0.0, 0.0), offset, BackgroundRepeat::Repeat),
        DisplayCommand::PopClip,
    ];
    let (frame, _) = draw(&gpu, |r| r.upload_image("tile.png", w, h, &tile).unwrap(), &list);
    for y in 0..VIEW_H {
        for x in 0..VIEW_W {
            let inside = (x as f32) >= clip.x && (x as f32) < clip.x + clip.width && (y as f32) >= clip.y && (y as f32) < clip.y + clip.height;
            let (lx, ly) = (x as f32 - rect.x - offset.0, y as f32 - rect.y - offset.1);
            let want = if inside { texel(&tile, w, lx.rem_euclid(w as f32) as u32, ly.rem_euclid(h as f32) as u32) } else { WHITE };
            assert_eq!(rgb_at(&frame, x, y), want, "at ({x}, {y})");
        }
    }
}

/// A mask is tiled the same way: a binary alpha mask repeated paints the colour exactly where its tiles are opaque.
#[test]
fn a_repeating_mask_paints_through_the_tiles_it_covers() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let (w, h) = (4u32, 4u32);
    let alpha: Vec<u8> = (0..w * h).flat_map(|i| [0, 0, 0, if (i % w + i / w) % 2 == 0 { 255 } else { 0 }]).collect();
    let rect = Rect::new(16.0, 8.0, 100.0, 60.0);
    let offset = (1.0, 2.0);
    let color = Color::new(10, 120, 200, 1.0);
    let list = vec![
        page(),
        DisplayCommand::MaskedColor {
            color,
            url: "mask.png".into(),
            rect,
            size: BackgroundSize::Auto,
            position: (0.0, 0.0),
            offset,
            repeat: BackgroundRepeat::Repeat,
        },
    ];
    let (frame, stats) = draw(&gpu, |r| r.upload_mask_image("mask.png", w, h, &alpha).unwrap(), &list);
    assert!(stats.quads <= 2, "{} quads", stats.quads);
    for y in 0..VIEW_H {
        for x in 0..VIEW_W {
            let inside = (x as f32) >= rect.x && (x as f32) < rect.x + rect.width && (y as f32) >= rect.y && (y as f32) < rect.y + rect.height;
            let (lx, ly) = (x as f32 - rect.x - offset.0, y as f32 - rect.y - offset.1);
            let (tx, ty) = (lx.rem_euclid(w as f32) as u32, ly.rem_euclid(h as f32) as u32);
            let covered = inside && (tx + ty) % 2 == 0;
            let want = if covered { [10, 120, 200] } else { WHITE };
            assert_eq!(rgb_at(&frame, x, y), want, "at ({x}, {y})");
        }
    }
}

/// The CPU model of a wrapped bilinear sample of `img` at tile coordinates (`u`, `v`) in tile units.
fn wrapped_bilinear(img: &[u8], w: u32, h: u32, u: f32, v: f32) -> [f32; 3] {
    let (fx, fy) = (u * w as f32 - 0.5, v * h as f32 - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (ax, ay) = (fx - x0, fy - y0);
    let at = |x: f32, y: f32| texel(img, w, (x as i64).rem_euclid(w as i64) as u32, (y as i64).rem_euclid(h as i64) as u32);
    let mut out = [0.0; 3];
    for (k, o) in out.iter_mut().enumerate() {
        let top = at(x0, y0)[k] as f32 * (1.0 - ax) + at(x0 + 1.0, y0)[k] as f32 * ax;
        let bottom = at(x0, y0 + 1.0)[k] as f32 * (1.0 - ax) + at(x0 + 1.0, y0 + 1.0)[k] as f32 * ax;
        *o = top * (1.0 - ay) + bottom * ay;
    }
    out
}

/// Scaled tiles, fractional positions and `round` (a whole number of rescaled tiles, positioned like any
/// repeating tile): every pixel within a rounding step of a wrapped bilinear sample of the tiling.
#[test]
fn scaled_and_rounded_tiles_match_a_wrapped_bilinear_model() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let (w, h) = (6u32, 4u32);
    let tile = image(w, h);
    let rect = Rect::new(20.0, 30.0, 120.0, 80.0);
    for (repeat, size, position, offset) in [
        (BackgroundRepeat::Repeat, (9.0f32, 6.0f32), (0.0f32, 0.0f32), (0.0f32, 0.0f32)),
        (BackgroundRepeat::Repeat, (9.0, 6.0), (0.0, 0.0), (3.0, 2.0)),
        (BackgroundRepeat::Repeat, (13.0, 7.0), (0.5, 0.5), (0.0, 0.0)),
        (BackgroundRepeat::Round, (17.0, 11.0), (0.0, 0.0), (0.0, 0.0)),
        (BackgroundRepeat::Round, (17.0, 11.0), (0.0, 0.0), (5.0, 3.0)),
        (BackgroundRepeat::Round, (17.0, 11.0), (0.5, 0.5), (-3.25, 5.5)),
        (BackgroundRepeat::Round, (50.0, 30.0), (0.5, 0.5), (0.0, 0.0)),
    ] {
        let list = vec![page(), background(rect, px(size.0, size.1), position, offset, repeat)];
        let (frame, _) = draw(&gpu, |r| r.upload_image("tile.png", w, h, &tile).unwrap(), &list);
        // Chrome 159 reference sizes at 120x80, including the fractional periods.
        let (tw, th) = match (repeat, size) {
            (BackgroundRepeat::Round, (17.0, 11.0)) => (17.140625, 11.421875),
            (BackgroundRepeat::Round, (50.0, 30.0)) => (60.0, 26.65625),
            _ => size,
        };
        let (sx, sy) = ((rect.width - size.0) * position.0 + offset.0, (rect.height - size.1) * position.1 + offset.1);
        let mut worst = 0.0f32;
        for y in rect.y as u32..(rect.y + rect.height) as u32 {
            for x in rect.x as u32..(rect.x + rect.width) as u32 {
                let (lx, ly) = (x as f32 + 0.5 - rect.x - sx, y as f32 + 0.5 - rect.y - sy);
                let want = wrapped_bilinear(&tile, w, h, (lx / tw).rem_euclid(1.0), (ly / th).rem_euclid(1.0));
                let got = rgb_at(&frame, x, y);
                for k in 0..3 {
                    worst = worst.max((got[k] as f32 - want[k]).abs());
                }
            }
        }
        eprintln!("{repeat:?} size {size:?} position {position:?} offset {offset:?}: worst channel error {worst:.2}");
        assert!(worst <= 3.0, "{repeat:?} size {size:?} position {position:?} offset {offset:?}: error {worst}");
    }
}

/// The fractional gaps in `space` filter the edges. A single image still clamps.
#[test]
fn space_and_no_repeat_keep_their_placement() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let (w, h) = (6u32, 4u32);
    let tile = image(w, h);
    let rect = Rect::new(20.0, 30.0, 100.0, 40.0);
    let single = Rect::new(20.0, 80.0, 100.0, 40.0);
    let list = [
        page(),
        background(rect, BackgroundSize::Auto, (0.0, 0.0), (0.0, 0.0), BackgroundRepeat::Space),
        background(single, BackgroundSize::Auto, (0.0, 0.0), (0.0, 0.0), BackgroundRepeat::NoRepeat),
    ];
    let (frame, _) = draw(&gpu, |r| r.upload_image("tile.png", w, h, &tile).unwrap(), &list);
    // Chrome 159, 16 copies with a 17/64 px gap. The last pixel blends
    // with transparent padding even though the tile reaches the edge.
    for (x, expected) in [
        (19, WHITE),
        (20, [32, 20, 90]),
        (25, [215, 65, 122]),
        (26, [77, 37, 102]),
        (119, [216, 66, 122]),
        (120, WHITE),
    ] {
        let got = rgb_at(&frame, x, 30);
        assert!(got.iter().zip(expected).all(|(&a, b)| a.abs_diff(b) <= 2), "x={x}: {got:?} vs {expected:?}");
    }
    assert_eq!(rgb_at(&frame, 20, 80), texel(&tile, w, 0, 0));
    assert_eq!(rgb_at(&frame, 25, 80), texel(&tile, w, 5, 0));
    assert_eq!(rgb_at(&frame, 26, 80), WHITE);
}

/// A 2 px tile over a 50,000 px box has texture coordinates up to 25,000. The far end of the box, the part of
/// it a long page shows after a long scroll, must still land on the right texel: no drift from the f32
/// coordinates (a texel is 1/2 there, a coordinate at 25,000 resolves to about 0.002).
#[test]
fn the_far_end_of_a_tall_repeat_still_lands_on_its_texels() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no GPU adapter");
        return;
    };
    let tile = image(2, 2);
    // The box starts 49,900 px above the target, so rows 0..240 of the target show its rows 49,900..50,140... which
    // the box does not have: it ends at 50,000, i.e. at target row 100. Rows 0..100 are what is checked.
    let rect = Rect::new(0.0, -49_900.0, VIEW_W as f32, 50_000.0);
    let list = vec![page(), background(rect, BackgroundSize::Auto, (0.0, 0.0), (0.0, 0.0), BackgroundRepeat::Repeat)];
    let (frame, _) = draw(&gpu, |r| r.upload_image("tile.png", 2, 2, &tile).unwrap(), &list);
    for y in 0..100u32 {
        for x in 0..VIEW_W {
            let ly = (y as i64 + 49_900) as u32;
            assert_eq!(rgb_at(&frame, x, y), texel(&tile, 2, x % 2, ly % 2), "at ({x}, {y})");
        }
    }
    assert_eq!(rgb_at(&frame, 0, 100), WHITE, "below the box");
}
