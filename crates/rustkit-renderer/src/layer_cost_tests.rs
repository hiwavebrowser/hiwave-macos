//! What a compositing layer costs (LAT13): every opacity or filter group is
//! drawn into a layer and composited back. Before LAT13 each layer took four
//! `queue.submit` calls (flush under it, clear, flush into it, composite),
//! and 50 opacity layers took 15.3 ms a frame in a 400x300 headless view
//! against 0.47 ms with none.
//!
//! Where the time went (release, this table, Apple M-series): 11.2 ms for
//! 50 layers, 151 submits; the CPU side 5.1 ms (1.1 ms in `queue.submit`,
//! the rest a vertex and an index buffer per draw), the GPU side about
//! 50 us a render pass whatever it draws (150 passes); no layer texture was
//! allocated per frame (they were already kept by depth). One submit alone
//! made it slower (the GPU then starts at the end of the list): the passes
//! and the buffers were the cost. Now: one pass per used layer texture and
//! one for the frame, one buffer for the frame's vertices and indices, one
//! submit; 50 layers 1.6 ms against 1.55 ms with none (both mostly the
//! wait for the GPU to report back).
//!
//! The timing table is an ignored test:
//! `cargo test --release -p rustkit-renderer --lib -- --ignored layer_cost_table --nocapture`.
//! The GPU tests skip, loudly, where no adapter exists.

use super::*;
use std::time::Instant;

const VIEW_W: u32 = 400;
const VIEW_H: u32 = 300;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

struct Gpu {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
}

fn gpu() -> Option<Gpu> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::all(),
        ..Default::default()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))?;
    let (device, queue) = pollster::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("layer cost test device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::Performance,
        },
        None,
    ))
    .ok()?;
    Some(Gpu {
        device: Arc::new(device),
        queue: Arc::new(queue),
    })
}

fn renderer(gpu: &Gpu) -> Renderer {
    let mut r = Renderer::new(gpu.device.clone(), gpu.queue.clone(), FORMAT).expect("renderer");
    r.set_viewport_size(VIEW_W, VIEW_H);
    r
}

fn fill(x: f32, y: f32, w: f32, h: f32, color: Color) -> DisplayCommand {
    DisplayCommand::SolidColor(color, Rect::new(x, y, w, h))
}

/// A white page and `n` half-transparent boxes, each its own opacity group,
/// in a grid of 10 columns (the engine's list for `n` boxes with
/// `opacity: 0.5`).
fn opacity_page(n: usize) -> Vec<DisplayCommand> {
    let mut list = vec![fill(0.0, 0.0, VIEW_W as f32, VIEW_H as f32, Color::new(255, 255, 255, 1.0))];
    for i in 0..n {
        let (x, y) = ((i % 10) as f32 * 40.0, (i / 10) as f32 * 40.0);
        list.push(DisplayCommand::PushOpacity(0.5));
        list.push(fill(x + 2.0, y + 2.0, 36.0, 36.0, Color::new((i * 5 % 256) as u8, 80, 200, 1.0)));
        list.push(DisplayCommand::PopOpacity);
    }
    list
}

/// Milliseconds for one frame: CPU work plus waiting for the GPU.
fn time_frame(gpu: &Gpu, r: &mut Renderer, view: &wgpu::TextureView, list: &[DisplayCommand]) -> f64 {
    let t = Instant::now();
    r.execute(list, view).expect("execute");
    gpu.device.poll(wgpu::Maintain::Wait);
    t.elapsed().as_secs_f64() * 1e3
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

/// Median frame time over `frames` frames after a few warm-up frames.
fn frame_ms(gpu: &Gpu, list: &[DisplayCommand], frames: usize) -> (f64, FrameStats) {
    let mut r = renderer(gpu);
    let (_texture, view) = screenshot::create_offscreen_target(&gpu.device, VIEW_W, VIEW_H, FORMAT);
    for _ in 0..5 {
        time_frame(gpu, &mut r, &view, list);
    }
    let ms = median((0..frames).map(|_| time_frame(gpu, &mut r, &view, list)).collect());
    (ms, r.last_frame_stats())
}

#[test]
#[ignore = "timing table; run with --release --ignored --nocapture"]
fn layer_cost_table() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP layer_cost_table: no GPU adapter");
        return;
    };
    println!("{:>8} {:>10} {:>8}", "layers", "ms/frame", "submits");
    for n in [0usize, 1, 10, 50, 100] {
        let (ms, stats) = frame_ms(&gpu, &opacity_page(n), 50);
        println!("{n:>8} {ms:>10.3} {:>8}", stats.submits);
    }
}

/// LAT13: a frame's layers are recorded into one command encoder and
/// submitted once, however many groups the list opens.
#[test]
fn fifty_opacity_layers_are_submitted_once() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP fifty_opacity_layers_are_submitted_once: no GPU adapter");
        return;
    };
    let mut r = renderer(&gpu);
    let (_texture, view) = screenshot::create_offscreen_target(&gpu.device, VIEW_W, VIEW_H, FORMAT);
    for n in [0usize, 1, 50] {
        r.execute(&opacity_page(n), &view).expect("execute");
        assert_eq!(r.last_frame_stats().submits, 1, "{n} opacity layers");
    }
}

/// LAT13: 50 opacity layers in a 400x300 view took 15.3 ms a frame in a
/// debug build (11.2 ms release) with four submits and four passes each,
/// and a pass costs about 50 us of GPU time whatever it draws. The test
/// catches a return to a pass per layer, so it counts the passes: one for
/// the layer texture the 50 separate boxes share and one for the frame.
/// The pass-per-layer path is counted too, so a counter that misses its
/// passes does not pass for a cheap frame.
///
/// It was timed before (HOSTED-LAYER-BUDGET): within 4 ms of no layers,
/// then three times under the pass-per-layer path. Both failed on a busy
/// machine, the second at 5.6 ms against 12.8. The times are still printed.
#[test]
fn fifty_opacity_layers_cost_far_less_than_a_pass_per_layer() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP fifty_opacity_layers_cost_far_less_than_a_pass_per_layer: no GPU adapter");
        return;
    };
    const LAYERS: usize = 50;
    let list = opacity_page(LAYERS);
    let (ms, passes) = way_frame(&gpu, &list, Way::Deferred, 21);
    let (each_ms, each_passes) = way_frame(&gpu, &list, Way::PassPerLayer, 21);
    let (none_ms, none_passes) = way_frame(&gpu, &opacity_page(0), Way::Deferred, 21);
    println!(
        "50 layers {ms:.3} ms/frame in {passes} passes, a pass per layer {each_ms:.3} ms/frame in {each_passes}, \
         none {none_ms:.3} ms/frame in {none_passes}"
    );
    assert!(each_passes >= LAYERS as u64, "the pass-per-layer path was counted at {each_passes} passes");
    assert_eq!(passes, 2, "50 opacity layers: one pass for the texture they share, one for the frame");
}

/// The median frame time of a renderer drawing `list` its `way`, after a few
/// warm-up frames, and the passes its last frame recorded.
fn way_frame(gpu: &Gpu, list: &[DisplayCommand], way: Way, frames: usize) -> (f64, u64) {
    let mut r = case_renderer(gpu, (VIEW_W, VIEW_H), way, false, (0.0, 0.0));
    let (_texture, view) = screenshot::create_offscreen_target(&gpu.device, VIEW_W, VIEW_H, FORMAT);
    for _ in 0..5 {
        time_frame(gpu, &mut r, &view, list);
    }
    let mut passes = 0;
    let times = (0..frames)
        .map(|_| {
            r.passes.take();
            let ms = time_frame(gpu, &mut r, &view, list);
            passes = r.passes.take();
            ms
        })
        .collect();
    (median(times), passes)
}

fn text(s: &str, x: f32, y: f32, color: Color) -> DisplayCommand {
    DisplayCommand::Text {
        text: s.to_string(),
        x,
        y,
        color,
        font_size: 14.0,
        font_family: "sans-serif".to_string(),
        font_weight: 400,
        font_style: 0,
        advances: Some(vec![7.0; s.chars().count()]),
        ascent: Some(13.0),
        run: None,
        faces: None,
        undilated: false,
    }
}

fn image(url: &str, x: f32, y: f32, w: f32, h: f32) -> DisplayCommand {
    let r = Rect::new(x, y, w, h);
    DisplayCommand::Image {
        url: url.to_string(),
        src_rect: None,
        dest_rect: r,
        object_fit: ObjectFit::Fill,
        content_box: r,
        object_position: (0.5, 0.5),
        object_position_offset: (0.0, 0.0),
        opacity: 1.0,
        current_color: Color::new(0, 0, 0, 1.0),
    }
}

// invert(1), then a matrix that copies red into every channel (CSS
// `filter` matrices as `rustkit_layout::filter` builds them).
const INVERT: [f32; 20] = [
    -1.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0,
];
const SEPIA_ISH: [f32; 20] = [
    0.4, 0.7, 0.2, 0.0, 0.0, 0.3, 0.6, 0.2, 0.0, 0.0, 0.2, 0.5, 0.1, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0,
];

fn c(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color::new(r, g, b, a)
}

use DisplayCommand::{PopClip, PopFilter, PopOpacity, PopTransform, PushClip, PushFilter, PushOpacity};

/// Lists that take every turn of the layer paths: nesting, overlapping and
/// separate siblings (more overlapping ones at a depth than there are layer
/// slots, so the frame falls back), filters, text, images, clips,
/// rotation, fractional edges, groups off screen and empty, a group left
/// open at the end.
fn layer_cases() -> Vec<(&'static str, Vec<DisplayCommand>)> {
    let white = c(255, 255, 255, 1.0);
    let bg = || fill(0.0, 0.0, VIEW_W as f32, VIEW_H as f32, c(240, 236, 220, 1.0));
    let mut cases = vec![("fifty separate", opacity_page(50))];
    cases.push((
        "nested three deep, overlapping their parents",
        vec![
            bg(),
            PushOpacity(0.8),
            fill(10.0, 10.0, 200.0, 150.0, c(200, 30, 30, 1.0)),
            PushOpacity(0.6),
            fill(60.0, 40.0, 200.0, 150.0, c(30, 200, 30, 1.0)),
            PushOpacity(0.5),
            fill(110.0, 70.0, 200.0, 150.0, c(30, 30, 200, 1.0)),
            text("inner text", 120.0, 80.0, white),
            PopOpacity,
            fill(20.0, 200.0, 80.0, 30.0, c(0, 0, 0, 0.5)),
            PopOpacity,
            PopOpacity,
        ],
    ));
    for n in [3usize, 4, 5, 9] {
        let mut list = vec![bg()];
        for i in 0..n {
            list.push(PushOpacity(0.3 + 0.05 * i as f32));
            list.push(fill(20.0 + 15.0 * i as f32, 20.0 + 10.0 * i as f32, 150.0, 100.0, c((40 * i % 256) as u8, 90, 160, 1.0)));
            list.push(text("over", 30.0 + 15.0 * i as f32, 30.0, c(0, 0, 0, 1.0)));
            list.push(PopOpacity);
        }
        let name = match n {
            3 => "3 overlapping",
            4 => "4 overlapping",
            5 => "5 overlapping",
            _ => "9 overlapping",
        };
        cases.push((name, list));
    }
    cases.push((
        "filters, faded inside and out, overlapping",
        vec![
            bg(),
            PushFilter(INVERT),
            fill(10.0, 10.0, 120.0, 120.0, c(200, 100, 50, 1.0)),
            PushOpacity(0.5),
            fill(60.0, 60.0, 120.0, 120.0, c(20, 160, 220, 1.0)),
            PopOpacity,
            PopFilter,
            PushOpacity(0.7),
            PushFilter(SEPIA_ISH),
            fill(100.0, 30.0, 150.0, 90.0, c(10, 200, 90, 0.8)),
            image("a.png", 150.0, 50.0, 40.0, 40.0),
            PopFilter,
            PopOpacity,
            PushFilter(INVERT),
            PopFilter,
            PushFilter(SEPIA_ISH),
            fill(300.0, 200.0, 60.0, 60.0, c(250, 20, 20, 1.0)),
            PopFilter,
        ],
    ));
    cases.push((
        "text, images and a clip inside groups",
        vec![
            bg(),
            text("under the groups", 10.0, 5.0, c(0, 0, 0, 1.0)),
            PushOpacity(0.5),
            image("a.png", 5.0, 10.0, 60.0, 60.0),
            text("faded text", 10.0, 30.0, c(0, 0, 0, 1.0)),
            PopOpacity,
            PushClip(Rect::new(100.0, 100.0, 80.0, 50.0)),
            PushOpacity(0.4),
            fill(80.0, 80.0, 200.0, 200.0, c(255, 0, 128, 1.0)),
            image("b.png", 120.0, 90.0, 100.0, 100.0),
            PopOpacity,
            PopClip,
            fill(150.0, 20.0, 60.0, 60.0, c(0, 100, 0, 0.7)),
        ],
    ));
    cases.push((
        "rotated and fractional groups",
        vec![
            bg(),
            DisplayCommand::PushTransform {
                matrix: [0.866, 0.5, -0.5, 0.866, 0.0, 0.0],
                origin: (200.0, 150.0),
            },
            PushOpacity(0.6),
            fill(150.3, 100.7, 100.4, 80.2, c(30, 60, 200, 1.0)),
            text("tilted", 160.0, 120.0, white),
            PopOpacity,
            PopTransform,
            PushOpacity(0.55),
            fill(10.25, 250.5, 33.3, 20.6, c(200, 10, 10, 1.0)),
            PopOpacity,
            PushOpacity(0.55),
            fill(43.6, 250.5, 33.3, 20.6, c(10, 10, 200, 1.0)),
            PopOpacity,
        ],
    ));
    cases.push((
        "off screen, empty, and one left open",
        vec![
            PushOpacity(0.5),
            PopOpacity,
            bg(),
            PushOpacity(0.5),
            fill(-200.0, -200.0, 50.0, 50.0, c(0, 0, 0, 1.0)),
            PopOpacity,
            PushOpacity(0.5),
            fill(380.0, 280.0, 100.0, 100.0, c(0, 120, 0, 1.0)),
            PopOpacity,
            PopOpacity,
            PushOpacity(0.3),
            fill(50.0, 50.0, 100.0, 100.0, c(90, 0, 90, 1.0)),
        ],
    ));
    cases.push(("an empty group only", vec![PushOpacity(0.5), PopOpacity]));
    cases
}

/// How a frame is drawn: the deferred path, the pass-per-layer path, and
/// that path with each pass submitted on its own (what develop did).
#[derive(Clone, Copy, Debug)]
enum Way {
    Deferred,
    PassPerLayer,
    SubmitPerPass,
}

fn draw_case(gpu: &Gpu, list: &[DisplayCommand], way: Way, transparent: bool, scroll: (f32, f32)) -> Vec<u8> {
    let mut r = case_renderer(gpu, (VIEW_W, VIEW_H), way, transparent, scroll);
    draw_frame(gpu, &mut r, (VIEW_W, VIEW_H), list)
}

/// A renderer for one case: a `size` viewport, two test images, drawn
/// `way`.
fn case_renderer(gpu: &Gpu, size: (u32, u32), way: Way, transparent: bool, scroll: (f32, f32)) -> Renderer {
    let mut r = renderer(gpu);
    r.set_viewport_size(size.0, size.1);
    let px: Vec<u8> = [30u8, 120, 200, 255].repeat(16 * 16);
    let half: Vec<u8> = [200u8, 50, 20, 128].repeat(16 * 16);
    r.upload_image("a.png", 16, 16, &px).unwrap();
    r.upload_image("b.png", 16, 16, &half).unwrap();
    r.set_clear_color([0.2, 0.4, 0.6, 1.0]);
    r.set_transparent(transparent);
    r.legacy_layers = !matches!(way, Way::Deferred);
    r.immediate_submits = matches!(way, Way::SubmitPerPass);
    r.set_scroll_offset(scroll);
    r
}

/// One frame of `list` on `r`, read back.
fn draw_frame(gpu: &Gpu, r: &mut Renderer, size: (u32, u32), list: &[DisplayCommand]) -> Vec<u8> {
    let (texture, view) = screenshot::create_offscreen_target(&gpu.device, size.0, size.1, FORMAT);
    r.execute(list, &view).expect("execute");
    let readback = screenshot::GpuReadbackBuffer::new(&gpu.device, size.0, size.1);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    readback.copy_from_texture(&mut encoder, &texture);
    gpu.queue.submit(std::iter::once(encoder.finish()));
    readback.read_data_sync(&gpu.device).expect("readback")
}

fn differing_bytes(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).filter(|(a, b)| a != b).count()
}

/// LAT13: the deferred path draws the pixels the pass-per-layer path drew,
/// and that path the pixels it drew with a submit per pass, exactly.
#[test]
fn layered_frames_are_pixel_identical_on_every_path() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP layered_frames_are_pixel_identical_on_every_path: no GPU adapter");
        return;
    };
    for (what, list) in layer_cases() {
        for (transparent, scroll) in [(false, (0.0, 0.0)), (true, (0.0, 0.0)), (false, (13.0, 41.5))] {
            let want = draw_case(&gpu, &list, Way::SubmitPerPass, transparent, scroll);
            for way in [Way::PassPerLayer, Way::Deferred] {
                let got = draw_case(&gpu, &list, way, transparent, scroll);
                let diff = want.iter().zip(&got).filter(|(a, b)| a != b).count();
                assert!(
                    diff == 0,
                    "{what} (transparent {transparent}, scroll {scroll:?}): {way:?} differs in {diff} bytes"
                );
            }
        }
    }
}

/// The overlapping cases really take the turns they are there for.
#[test]
fn overlapping_groups_share_no_slot_and_fall_back_past_the_slots() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP overlapping_groups_share_no_slot_and_fall_back_past_the_slots: no GPU adapter");
        return;
    };
    let cases = layer_cases();
    let list = |name: &str| cases.iter().find(|(w, _)| *w == name).unwrap().1.clone();
    let mut r = renderer(&gpu);
    let (_texture, view) = screenshot::create_offscreen_target(&gpu.device, VIEW_W, VIEW_H, FORMAT);
    r.execute(&list("fifty separate"), &view).unwrap();
    assert_eq!(r.layer_slots[0].len(), 1, "50 separate boxes share one layer texture");
    r.execute(&list("4 overlapping"), &view).unwrap();
    assert_eq!(r.layer_slots[0].len(), LAYER_SLOTS_PER_DEPTH, "each overlapping group its own");
    assert_eq!(r.last_frame_stats().submits, 1);
    r.execute(&list("5 overlapping"), &view).unwrap();
    assert_eq!(r.layer_slots[0].len(), LAYER_SLOTS_PER_DEPTH, "no more than that");
    assert_eq!(r.last_frame_stats().submits, 1, "the fallback frame is still one submit");
}

/// The reviewer's view for the glyph-atlas cases (#992 R1).
const WALL: (u32, u32) = (1600, 1200);

/// A run of `s` at `size` px, advances and ascent as layout would ship
/// them.
fn text_sized(s: &str, x: f32, y: f32, size: f32, color: Color) -> DisplayCommand {
    DisplayCommand::Text {
        text: s.to_string(),
        x,
        y,
        color,
        font_size: size,
        font_family: "sans-serif".to_string(),
        font_weight: 400,
        font_style: 0,
        advances: Some(vec![size; s.chars().count()]),
        ascent: Some((size * 0.88).round()),
        run: None,
        faces: None,
        undilated: false,
    }
}

/// A white 1600x1200 page and `layers` opacity groups over it, each a wall
/// of ideographs no other wall uses (from `first` on), `sizes` px in turn,
/// filling the view. Every glyph is new to the atlas, so one wall at 64px
/// is about 450 glyphs and a 2048² atlas holds about 1,000 of them: three
/// walls need more than one atlas, six more than two (the reviewer's case
/// on #992: five layers of 1,300 CJK glyphs at 40-56px).
fn glyph_walls(layers: usize, sizes: &[f32], first: u32) -> Vec<DisplayCommand> {
    let (w, h) = (WALL.0 as f32, WALL.1 as f32);
    let mut list = vec![fill(0.0, 0.0, w, h, c(255, 255, 255, 1.0))];
    let mut next = first;
    for k in 0..layers {
        let size = sizes[k % sizes.len()];
        list.push(PushOpacity(0.9));
        glyph_rows(&mut list, (h / size) as usize, size, &mut next, c(20, 20, 20 + (k * 40) as u8, 1.0));
        list.push(PopOpacity);
    }
    list
}

/// `rows` rows of ideographs at `size` px across the view, from `*next`
/// on, each glyph new.
fn glyph_rows(list: &mut Vec<DisplayCommand>, rows: usize, size: f32, next: &mut u32, color: Color) {
    let cols = (WALL.0 as f32 / size) as usize;
    for row in 0..rows {
        let s: String = (0..cols)
            .map(|_| {
                let ch = char::from_u32(*next).expect("an ideograph");
                *next += 1;
                ch
            })
            .collect();
        list.push(text_sized(&s, 0.0, row as f32 * size, size, color));
    }
}

/// A renderer with atlases of `atlas` px a side, for a frame that does not fit the usual ones.
fn roomy(gpu: &Gpu, size: (u32, u32), atlas: u32) -> Renderer {
    let mut r = case_renderer(gpu, size, Way::Deferred, false, (0.0, 0.0));
    let layout = r.texture_bind_group_layout.clone();
    r.glyph_cache = GlyphCache::sized(&gpu.device, &gpu.queue, layout, atlas).unwrap();
    r
}

/// Bytes more than one level apart: a glyph elsewhere in an atlas of another size may round so.
fn visibly_differing(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 1).count()
}

/// #992 R1: a frame whose glyphs do not fit the glyph atlas. Recorded into
/// one encoder and submitted once, every pass samples the atlas as it is at
/// the end of the frame, so all text recorded before the atlas last started
/// over is drawn from the glyphs written over its own (1.7 M of 1.9 M
/// pixels differed at 1600x1200). Such a frame is drawn a pass at a time,
/// and what is batched is drawn before the atlas starts over.
#[test]
fn a_frame_past_the_glyph_atlas_draws_every_glyph() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP a_frame_past_the_glyph_atlas_draws_every_glyph: no GPU adapter");
        return;
    };
    for (what, layers, sizes) in [
        ("six walls, past two atlases", 6usize, &[56.0f32, 64.0, 72.0][..]),
        ("three walls, past one atlas", 3, &[64.0][..]),
    ] {
        let list = glyph_walls(layers, sizes, 0x4E00);
        let mut small = case_renderer(&gpu, WALL, Way::SubmitPerPass, false, (0.0, 0.0));
        draw_frame(&gpu, &mut small, WALL, &list);
        assert!(small.glyph_cache.resets() >= 1, "{what}: the case must fill the atlas");
        let mut reference = roomy(&gpu, WALL, 4096);
        let want = draw_frame(&gpu, &mut reference, WALL, &list);
        assert_eq!(reference.glyph_cache.resets(), 0, "{what}: the reference must fit its atlas");
        let mut r = case_renderer(&gpu, WALL, Way::Deferred, false, (0.0, 0.0));
        let got = draw_frame(&gpu, &mut r, WALL, &list);
        let diff = visibly_differing(&want, &got);
        assert_eq!(diff, 0, "{what}: {diff} bytes differ from a frame whose glyphs all fit");
        // One retry at most: a walk that reset the atlas twice goes straight
        // to the pass-at-a-time walk (six walls); one that reset it once is
        // recorded again, and falls back when that walk resets it too
        // (three walls: the second walk starts with the glyphs after the
        // reset and adds those before it).
        let stats = r.last_frame_stats();
        assert!(stats.per_pass, "{what}: drawn a pass at a time ({stats:?})");
        assert!(stats.submits > 1, "{what}: a submit per pass ({stats:?})");
        assert_eq!(stats.rebuilds, if layers == 6 { 1 } else { 2 }, "{what}: walks after the first ({stats:?})");
    }
}

/// An atlas reset mid-frame when the frame's own glyphs fit: the frame is
/// recorded again, once, in one submit, and is the frame a fresh renderer
/// draws; the next frame of the same list is not rebuilt.
#[test]
fn an_atlas_reset_mid_frame_is_one_rebuild_and_one_submit() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP an_atlas_reset_mid_frame_is_one_rebuild_and_one_submit: no GPU adapter");
        return;
    };
    let page = glyph_walls(1, &[72.0], 0x4E00);
    let mut fresh = case_renderer(&gpu, WALL, Way::Deferred, false, (0.0, 0.0));
    let want = draw_frame(&gpu, &mut fresh, WALL, &page);
    let page_fill = fresh.glyph_cache.atlas_fill();
    let stats = fresh.last_frame_stats();
    assert!(
        stats.rebuilds == 0 && page_fill < 0.8,
        "the page must fit the atlas on its own (fill {page_fill}, {stats:?})"
    );

    // A renderer that showed other text first, enough that this page's
    // glyphs do not fit after it.
    let mut r = case_renderer(&gpu, WALL, Way::Deferred, false, (0.0, 0.0));
    let mut next = 0x6000u32;
    let mut fillers = 0;
    while r.glyph_cache.atlas_fill() + page_fill <= 1.05 {
        let mut other = vec![fill(0.0, 0.0, WALL.0 as f32, WALL.1 as f32, c(255, 255, 255, 1.0))];
        glyph_rows(&mut other, 4, 40.0, &mut next, c(0, 0, 0, 1.0));
        draw_frame(&gpu, &mut r, WALL, &other);
        fillers += 1;
        assert!(fillers < 40 && r.glyph_cache.resets() == 0, "filling the atlas: {fillers} frames");
    }

    let got = draw_frame(&gpu, &mut r, WALL, &page);
    let stats = r.last_frame_stats();
    assert_eq!(r.glyph_cache.resets(), 1, "the page's glyphs did not fit after the others ({stats:?})");
    assert_eq!((stats.rebuilds, stats.per_pass, stats.submits), (1, false, 1), "{stats:?}");
    let diff = differing_bytes(&want, &got);
    assert_eq!(diff, 0, "the rebuilt frame differs from a fresh renderer's in {diff} bytes");

    let again = draw_frame(&gpu, &mut r, WALL, &page);
    let stats = r.last_frame_stats();
    assert_eq!((stats.rebuilds, stats.submits, r.glyph_cache.resets()), (0, 1, 1), "{stats:?}");
    assert_eq!(differing_bytes(&want, &again), 0);
}

/// The same, when a part of the frame was submitted before the atlas
/// started over: the second walk draws the whole frame again.
#[test]
fn an_atlas_reset_after_a_part_was_submitted_draws_the_frame_again() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP an_atlas_reset_after_a_part_was_submitted_draws_the_frame_again: no GPU adapter");
        return;
    };
    let white = || fill(0.0, 0.0, WALL.0 as f32, WALL.1 as f32, c(255, 255, 255, 1.0));
    let mut page = vec![white()];
    for k in 0..300 {
        let (x, y) = ((k % 60) as f32 * 20.0, (k / 60) as f32 * 20.0);
        page.push(image("b.png", x, y, 16.0, 16.0));
        page.push(fill(x + 4.0, y + 4.0, 16.0, 16.0, c((k % 256) as u8, 90, 30, 0.5)));
    }
    glyph_rows(&mut page, (WALL.1 as f32 / 72.0) as usize, 72.0, &mut 0x4E00, c(20, 20, 20, 1.0));
    let mut fresh = case_renderer(&gpu, WALL, Way::Deferred, false, (0.0, 0.0));
    let want = draw_frame(&gpu, &mut fresh, WALL, &page);
    let (page_fill, stats) = (fresh.glyph_cache.atlas_fill(), fresh.last_frame_stats());
    assert_eq!((stats.rebuilds, stats.submits), (0, 2), "{stats:?}");

    let mut r = case_renderer(&gpu, WALL, Way::Deferred, false, (0.0, 0.0));
    let mut next = 0x6000u32;
    while r.glyph_cache.atlas_fill() + page_fill <= 1.05 {
        let mut other = vec![white()];
        glyph_rows(&mut other, 4, 40.0, &mut next, c(0, 0, 0, 1.0));
        draw_frame(&gpu, &mut r, WALL, &other);
        assert!(next < 0x9000 && r.glyph_cache.resets() == 0, "filling the atlas");
    }
    let got = draw_frame(&gpu, &mut r, WALL, &page);
    let stats = r.last_frame_stats();
    assert_eq!((stats.rebuilds, stats.per_pass, stats.submits), (1, false, 2), "{stats:?}");
    assert_eq!(differing_bytes(&want, &got), 0);
}

/// #992 R1 nit 2: layer textures other than the first at depth 0 that no
/// frame used for `LAYER_SLOT_IDLE_FRAMES` frames are dropped, and come
/// back with the same pixels when a frame needs them again.
#[test]
fn idle_layer_slots_are_dropped_and_come_back_alike() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP idle_layer_slots_are_dropped_and_come_back_alike: no GPU adapter");
        return;
    };
    let cases = layer_cases();
    let list = |name: &str| cases.iter().find(|(w, _)| *w == name).unwrap().1.clone();
    let size = (VIEW_W, VIEW_H);
    let mut r = case_renderer(&gpu, size, Way::Deferred, false, (0.0, 0.0));
    let first = draw_frame(&gpu, &mut r, size, &list("4 overlapping"));
    assert_eq!(r.layer_slots[0].len(), LAYER_SLOTS_PER_DEPTH);
    draw_frame(&gpu, &mut r, size, &list("nested three deep, overlapping their parents"));
    assert_eq!(r.layer_slots.len(), 3, "a slot at each depth");
    // The depth-0 extras have been idle since before the nested frame, the
    // deeper slots since after it: one more frame drops the lot.
    for frame in 1..=LAYER_SLOT_IDLE_FRAMES + 1 {
        draw_frame(&gpu, &mut r, size, &list("fifty separate"));
        if frame < LAYER_SLOT_IDLE_FRAMES {
            assert_eq!((r.layer_slots.len(), r.layer_slots[0].len()), (3, LAYER_SLOTS_PER_DEPTH), "kept through idle frame {frame}");
        }
    }
    assert_eq!((r.layer_slots.len(), r.layer_slots[0].len()), (1, 1), "idle slots dropped, the first at depth 0 kept");
    let back = draw_frame(&gpu, &mut r, size, &list("4 overlapping"));
    assert_eq!(r.layer_slots[0].len(), LAYER_SLOTS_PER_DEPTH, "made again when needed");
    assert_eq!(differing_bytes(&first, &back), 0, "the same frame after the slots came back");
}

/// Eight letters of about 1000 px, of which the atlas holds four: one heading at 500px on a Retina
/// display. The frame ends, and every letter is the one a renderer that draws nothing else draws.
#[cfg(target_os = "macos")]
#[test]
fn a_heading_larger_than_the_glyph_atlas_draws_every_letter() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP a_heading_larger_than_the_glyph_atlas_draws_every_letter: no GPU adapter");
        return;
    };
    const SIZE: (u32, u32) = (5760, 1200);
    let mut style = rustkit_css::ComputedStyle::new();
    style.font_family = "Arial".to_string();
    style.font_size = rustkit_css::Length::Px(1000.0);
    let run = rustkit_layout::shape_line_run("ABCDEFGH", &style, 1000.0, 0.0).expect("a Latin line has a run");
    assert_eq!(run.glyphs.len(), 8);
    let page = |runs: &[(f32, rustkit_layout::GlyphRun)]| {
        let mut list = vec![fill(0.0, 0.0, SIZE.0 as f32, SIZE.1 as f32, c(255, 255, 255, 1.0))];
        for (x, run) in runs {
            let mut text = text_sized("", *x, 50.0, 1000.0, c(0, 0, 0, 1.0));
            let DisplayCommand::Text { run: slot, ascent, .. } = &mut text else { unreachable!() };
            (*slot, *ascent) = (Some(run.clone().into()), Some(run.ascent));
            list.push(text);
        }
        list
    };
    let letters: Vec<_> = run
        .pen_positions(10.0)
        .into_iter()
        .zip(&run.glyphs)
        .map(|(x, glyph)| (x, rustkit_layout::GlyphRun { glyphs: vec![glyph.clone()], ..run.clone() }))
        .collect();
    let mut want = vec![255u8; (SIZE.0 * SIZE.1 * 4) as usize];
    for letter in &letters {
        let mut alone = case_renderer(&gpu, SIZE, Way::Deferred, false, (0.0, 0.0));
        let drawn = draw_frame(&gpu, &mut alone, SIZE, &page(std::slice::from_ref(letter)));
        assert!(drawn.iter().filter(|b| **b < 50).count() > 100_000, "a letter is mostly ink");
        want.iter_mut().zip(drawn).for_each(|(w, d)| *w = (*w).min(d));
    }
    for (what, list) in [("one run", page(&[(10.0, run.clone())])), ("a run a letter", page(&letters))] {
        let mut r = case_renderer(&gpu, SIZE, Way::Deferred, false, (0.0, 0.0));
        for frame in 0..2 {
            let start = std::time::Instant::now();
            let got = draw_frame(&gpu, &mut r, SIZE, &list);
            let took = start.elapsed();
            let stats = r.last_frame_stats();
            eprintln!("{what}, frame {frame}: {took:?} with the readback, {} resets so far, {stats:?}", r.glyph_cache.resets());
            assert!(stats.per_pass && stats.rebuilds <= 2, "{what}: {stats:?}");
            let diff = visibly_differing(&want, &got);
            assert_eq!(diff, 0, "{what}, frame {frame}: {diff} bytes of the letters differ");
        }
        assert!(r.glyph_cache.resets() <= 24, "{what}: {} resets in two frames", r.glyph_cache.resets());
    }
}

/// Two headings at 500px on a Retina display, sixteen letters of about 1000 px: within the frame's
/// glyph budget, so every letter is there.
#[cfg(target_os = "macos")]
#[test]
fn two_very_large_headings_lose_no_letter() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP two_very_large_headings_lose_no_letter: no GPU adapter");
        return;
    };
    const SIZE: (u32, u32) = (5760, 2400);
    let mut style = rustkit_css::ComputedStyle::new();
    style.font_family = "Arial".to_string();
    style.font_size = rustkit_css::Length::Px(1000.0);
    let mut list = vec![fill(0.0, 0.0, SIZE.0 as f32, SIZE.1 as f32, c(255, 255, 255, 1.0))];
    for (y, words) in [(50.0, "ABCDEFGH"), (1200.0, "JKLNPQRS")] {
        let run = rustkit_layout::shape_line_run(words, &style, 1000.0, 0.0).expect("a Latin line has a run");
        let mut text = text_sized("", 10.0, y, 1000.0, c(0, 0, 0, 1.0));
        let DisplayCommand::Text { run: slot, ascent, .. } = &mut text else { unreachable!() };
        (*slot, *ascent) = (Some(run.clone().into()), Some(run.ascent));
        list.push(text);
    }
    let mut reference = roomy(&gpu, SIZE, 8192);
    let want = draw_frame(&gpu, &mut reference, SIZE, &list);
    assert_eq!(reference.glyph_cache.resets(), 0, "the reference must fit its atlas");
    let mut r = case_renderer(&gpu, SIZE, Way::Deferred, false, (0.0, 0.0));
    for frame in 0..2 {
        let got = draw_frame(&gpu, &mut r, SIZE, &list);
        let stats = r.last_frame_stats();
        eprintln!("frame {frame}: {stats:?}");
        assert!(stats.per_pass && !stats.glyphs_left_out, "{stats:?}");
        assert_eq!(visibly_differing(&want, &got), 0, "frame {frame}");
    }
}

/// One frame's glyph work has a budget: 300 different glyphs of 1000 px, as masks and in colour, a
/// command each and all in one, write no more than it and one round of the atlases.
#[cfg(target_os = "macos")]
#[test]
fn a_frame_of_very_large_glyphs_stays_within_its_budget() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP a_frame_of_very_large_glyphs_stays_within_its_budget: no GPU adapter");
        return;
    };
    let most = (256 + 2 * (4 + 16)) << 20;
    let emoji = (0x1F300..0x1F700u32).filter(|c| !(0x1F3FB..=0x1F3FF).contains(c));
    for (what, first) in [("masks", None), ("colour", Some(emoji))] {
        let glyphs: String = match first {
            None => (0x4E00..0x4E00 + 300u32).filter_map(char::from_u32).collect(),
            Some(emoji) => emoji.filter_map(char::from_u32).take(300).collect(),
        };
        let mut one = vec![text_sized(&glyphs, 0.0, 0.0, 1000.0, c(0, 0, 0, 1.0))];
        // All of them in view, one over the other.
        let DisplayCommand::Text { advances, .. } = &mut one[0] else { unreachable!() };
        *advances = Some(vec![1.0; 300]);
        let each: Vec<_> = glyphs.chars().map(|g| text_sized(&g.to_string(), 0.0, 0.0, 1000.0, c(0, 0, 0, 1.0))).collect();
        for (how, mut list) in [("a command each", each), ("one command", one)] {
            // Ordinary text after them is drawn all the same.
            list.push(fill(0.0, 0.0, WALL.0 as f32, WALL.1 as f32, c(255, 255, 255, 1.0)));
            list.push(text_sized("Hamburg", 20.0, 20.0, 40.0, c(0, 0, 0, 1.0)));
            let mut alone = case_renderer(&gpu, WALL, Way::Deferred, false, (0.0, 0.0));
            let want = draw_frame(&gpu, &mut alone, WALL, &list[list.len() - 2..]);
            let mut r = case_renderer(&gpu, WALL, Way::Deferred, false, (0.0, 0.0));
            let start = std::time::Instant::now();
            let got = draw_frame(&gpu, &mut r, WALL, &list);
            let stats = r.last_frame_stats();
            eprintln!("{what}, {how}: {} MB, {:?}, {stats:?}", stats.glyph_bytes >> 20, start.elapsed());
            assert!(stats.glyph_bytes > 100 << 20, "{what}, {how}: the case must be a large one");
            assert!(stats.glyph_bytes <= most, "{what}, {how}: {} MB", stats.glyph_bytes >> 20);
            assert!(stats.glyphs_left_out, "{what}, {how}: {stats:?}");
            assert_eq!(visibly_differing(&want, &got), 0, "{what}, {how}: the text after them");
        }
    }
}
