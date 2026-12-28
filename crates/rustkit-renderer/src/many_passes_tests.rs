//! A frame of several thousand passes is submitted in parts
//! (`MAX_PASSES_PER_SUBMIT`), and is the frame a submit per pass draws.
//! Each test skips, loudly, where no wgpu adapter exists.

use super::*;
use rustkit_css::{ColorStop, Gradient, GradientDirection, LinearGradient};
use rustkit_layout::{BorderRadius, FilterStep};
use DisplayCommand::*;

const W: u32 = 400;
const H: u32 = 300;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

fn gpu() -> Option<(Arc<wgpu::Device>, Arc<wgpu::Queue>)> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor { backends: wgpu::Backends::all(), ..Default::default() });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None)).ok()?;
    Some((Arc::new(device), Arc::new(queue)))
}

/// The frame's pixels and how many submits it took. `each`: a submit per
/// pass, the reference.
fn measured(gpu: &(Arc<wgpu::Device>, Arc<wgpu::Queue>), list: &[DisplayCommand], each: bool) -> (Vec<u8>, u64, u64) {
    let (device, queue) = gpu;
    let mut r = Renderer::new(device.clone(), queue.clone(), FORMAT).expect("renderer");
    r.set_viewport_size(W, H);
    r.upload_image("a.png", 16, 16, &[30u8, 120, 200, 128].repeat(16 * 16)).unwrap();
    r.immediate_submits = each;
    r.legacy_layers = each;
    let (texture, view) = screenshot::create_offscreen_target(device, W, H, FORMAT);
    r.execute(list, &view).expect("execute");
    let submits = r.last_frame_stats().submits;
    let passes = r.passes.take();
    eprintln!("{} commands: {passes} passes, {submits} submits (reference={each})", list.len());
    let readback = screenshot::GpuReadbackBuffer::new(device, W, H);
    let mut encoder = device.create_command_encoder(&Default::default());
    readback.copy_from_texture(&mut encoder, &texture);
    queue.submit(std::iter::once(encoder.finish()));
    (readback.read_data_sync(device).expect("readback"), submits, passes)
}

fn draw(gpu: &(Arc<wgpu::Device>, Arc<wgpu::Queue>), list: &[DisplayCommand], each: bool) -> (Vec<u8>, u64) {
    let (pixels, submits, _) = measured(gpu, list, each);
    (pixels, submits)
}

fn c(k: usize, a: f32) -> Color {
    Color::new((k * 7 % 256) as u8, (k * 13 % 256) as u8, (k * 29 % 256) as u8, a)
}

/// A place for the `k`th thing: 20 columns, 14 rows, then over again.
fn at(k: usize) -> Rect {
    Rect::new((k % 20) as f32 * 20.0, (k / 20 % 14) as f32 * 20.0, 18.0, 18.0)
}

fn image(rect: Rect) -> DisplayCommand {
    Image {
        url: "a.png".to_string(),
        src_rect: None,
        dest_rect: rect,
        object_fit: ObjectFit::Fill,
        content_box: rect,
        object_position: (0.5, 0.5),
        object_position_offset: (0.0, 0.0),
        opacity: 1.0,
        current_color: Color::BLACK,
    }
}

fn gradient_text(k: usize) -> DisplayCommand {
    let stops = vec![ColorStop::new(c(k, 1.0), None), ColorStop::new(c(k + 9, 1.0), None)];
    let rect = at(k);
    GradientText {
        text: "ab".to_string(),
        x: rect.x,
        y: rect.y,
        font_size: 14.0,
        font_family: "sans-serif".to_string(),
        font_weight: 400,
        font_style: 0,
        gradient: Gradient::Linear(LinearGradient::new(GradientDirection::ToRight, stops)),
        rect,
        advances: Some(vec![8.0; 2]),
        ascent: Some(13.0),
        faces: None,
    }
}

fn masked(k: usize) -> DisplayCommand {
    MaskedColor {
        color: c(k, 0.5),
        url: "a.png".to_string(),
        rect: at(k),
        size: BackgroundSize::Auto,
        position: (0.0, 0.0),
        offset: (0.0, 0.0),
        repeat: BackgroundRepeat::NoRepeat,
    }
}

fn blur(rect: Rect, times: usize) -> DisplayCommand {
    BackdropFilter { rect, border_radius: BorderRadius::default(), steps: vec![FilterStep::Blur(1.0); times], own_groups: 0 }
}

/// `n` times what `item` gives, over a white page.
fn page(n: usize, item: impl Fn(usize) -> Vec<DisplayCommand>) -> Vec<DisplayCommand> {
    let white = SolidColor(Color::WHITE, Rect::new(0.0, 0.0, W as f32, H as f32));
    std::iter::once(white).chain((0..n).flat_map(item)).collect()
}

#[test]
fn a_frame_of_many_passes_is_submitted_in_parts() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no wgpu adapter");
        return;
    };
    // (what, the list, the least passes it takes)
    let cases: Vec<(&str, Vec<DisplayCommand>, u64)> = vec![
        ("images under fills", page(3000, |k| vec![image(at(k)), SolidColor(c(k, 0.5), at(k + 1)), SolidColor(c(k, 0.5), at(k))]), 2900),
        (
            "images under fills, each pair in a clip",
            page(3000, |k| {
                let clip = PushClipRounded { rect: at(k), radius: BorderRadius::uniform(6.0) };
                vec![clip, image(at(k)), SolidColor(c(k, 0.5), at(k)), PopClip]
            }),
            2900,
        ),
        ("gradient text over fills", page(3000, |k| vec![gradient_text(k), SolidColor(c(k, 0.5), at(k))]), 2900),
        ("masks over images", page(3000, |k| vec![image(at(k)), masked(k), SolidColor(c(k, 0.2), at(k))]), 2900),
        ("backdrop filters", page(800, |k| vec![SolidColor(c(k, 1.0), at(k)), blur(at(k), 1)]), 2400),
        ("one backdrop filter of many steps", page(1, |_| vec![image(at(0)), blur(at(0), 1500)]), 3000),
        // More than the layer textures at one depth hold: a few passes each.
        (
            "opacity groups over each other",
            page(256, |k| {
                let rect = Rect::new(20.0 + (k % 16) as f32, 20.0 + (k / 16) as f32, 100.0, 100.0);
                vec![PushOpacity(0.4), SolidColor(c(k, 1.0), rect), image(rect), SolidColor(c(k + 5, 0.5), rect), PopOpacity]
            }),
            700,
        ),
    ];
    for (what, list, passes) in cases {
        let (want, each) = draw(&gpu, &list, true);
        assert!(each >= passes, "{what}: {each} passes, the case needs {passes}");
        let (got, parts) = draw(&gpu, &list, false);
        let most = each / u64::from(MAX_PASSES_PER_SUBMIT) + 1;
        if list.iter().any(|cmd| matches!(cmd, BackdropFilter { .. } | PushOpacity(_))) {
            assert!(parts > 1 && parts <= most, "{what}: {each} passes in {parts} submits");
        } else {
            assert_eq!(parts, 1, "{what}: ordered draws fit in one submission");
        }
        let differ = want.iter().zip(&got).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "{what}: bytes that differ from a submit per pass");
    }
}

/// Frames of up to `MAX_PASSES_PER_SUBMIT` passes are still one submit.
#[test]
fn an_ordinary_frame_is_one_submit() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no wgpu adapter");
        return;
    };
    let list = page(200, |k| vec![image(at(k)), SolidColor(c(k, 0.5), at(k))]);
    let (want, each) = draw(&gpu, &list, true);
    assert!((150..u64::from(MAX_PASSES_PER_SUBMIT)).contains(&each), "{each} passes");
    let (got, parts) = draw(&gpu, &list, false);
    assert_eq!(parts, 1);
    assert!(want == got);
}

/// 256 groups inside each other: a layer each, recorded once the list has
/// been walked, so the frame's own pass comes after the first part.
#[test]
fn nested_groups_are_submitted_in_parts() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no wgpu adapter");
        return;
    };
    let n = MAX_OPACITY_LAYERS;
    let mut list = page(n, |k| vec![PushOpacity(0.999), SolidColor(c(k + 1, 1.0), at(k))]);
    list.extend((0..n).map(|_| PopOpacity));
    let (want, _) = draw(&gpu, &list, true);
    let (got, parts) = draw(&gpu, &list, false);
    assert_eq!(parts, 2, "a pass for each of {n} layers, and one for the frame");
    let differ = want.iter().zip(&got).filter(|(a, b)| a != b).count();
    assert_eq!(differ, 0, "bytes that differ from a submit per pass");
}

#[test]
fn flat_batches_share_bounded_passes_in_paint_order() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIPPED: no wgpu adapter");
        return;
    };
    let list = page(201, |k| vec![image(at(k)), SolidColor(c(k, 0.5), at(k))]);
    let (want, _, reference) = measured(&gpu, &list, true);
    let (got, _, passes) = measured(&gpu, &list, false);
    assert!(want == got, "every byte must match the pass-per-flush path");
    assert!(reference >= 200);
    assert!((2..=8).contains(&passes), "ordered batches should share bounded passes: {passes}");
}
