//! Gradient text is cut by the clips in force, like any other text, and a
//! glyph that a clip cuts keeps the gradient's colours up to the cut. Two
//! gradient tiles that meet inside a glyph rely on both.
//!
//! The GPU tests skip, loudly, where no adapter exists.

use super::*;
use rustkit_css::{ColorStop, GradientDirection, LinearGradient};

const VIEW_W: u32 = 360;
const VIEW_H: u32 = 140;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
const RED: Color = Color { r: 255, g: 0, b: 0, a: 1.0 };
const BLUE: Color = Color { r: 0, g: 0, b: 255, a: 1.0 };
const BLACK: Color = Color { r: 0, g: 0, b: 0, a: 1.0 };

/// The text drawn alone in black, then `list`, each over white: BGRA rows.
fn frames(list: &[DisplayCommand]) -> Option<(Vec<u8>, Vec<u8>)> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor { backends: wgpu::Backends::all(), ..Default::default() });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None)).ok()?;
    let (device, queue) = (Arc::new(device), Arc::new(queue));
    let draw = |list: &[DisplayCommand]| {
        let mut r = Renderer::new(device.clone(), queue.clone(), FORMAT).expect("renderer");
        r.set_viewport_size(VIEW_W, VIEW_H);
        let (texture, view) = screenshot::create_offscreen_target(&device, VIEW_W, VIEW_H, FORMAT);
        let page = Rect::new(0.0, 0.0, VIEW_W as f32, VIEW_H as f32);
        let mut all = vec![DisplayCommand::SolidColor(Color::new(255, 255, 255, 1.0), page)];
        all.extend_from_slice(list);
        r.execute(&all, &view).expect("execute");
        let readback = screenshot::GpuReadbackBuffer::new(&device, VIEW_W, VIEW_H);
        let mut encoder = device.create_command_encoder(&Default::default());
        readback.copy_from_texture(&mut encoder, &texture);
        queue.submit(std::iter::once(encoder.finish()));
        readback.read_data_sync(&device).expect("readback")
    };
    Some((draw(&[text(BLACK, BLACK, page_wide())]), draw(list)))
}

fn page_wide() -> Rect {
    Rect::new(0.0, 0.0, VIEW_W as f32, VIEW_H as f32)
}

/// Four wide letters whose bars reach from stem to stem, `from` to `to`
/// across `rect`.
fn text(from: Color, to: Color, rect: Rect) -> DisplayCommand {
    let stops = vec![ColorStop::new(from, Some(0.0)), ColorStop::new(to, Some(1.0))];
    DisplayCommand::GradientText {
        text: "HHHH".to_string(),
        x: 10.0,
        y: 10.0,
        font_size: 100.0,
        font_family: "Helvetica".to_string(),
        font_weight: 700,
        font_style: 0,
        gradient: rustkit_css::Gradient::Linear(LinearGradient::new(GradientDirection::ToRight, stops)),
        rect,
        advances: Some(vec![80.0; 4]),
        ascent: None,
        faces: None,
    }
}

/// `[r, g, b]` of every pixel fully inside a glyph, with its column.
fn ink<'a>(mask: &'a [u8], frame: &'a [u8]) -> impl Iterator<Item = (u32, [u8; 3])> + 'a {
    mask.chunks_exact(4).zip(frame.chunks_exact(4)).enumerate().filter_map(|(i, (m, f))| {
        (m[0] == 0 && m[1] == 0 && m[2] == 0).then_some((i as u32 % VIEW_W, [f[2], f[1], f[0]]))
    })
}

#[test]
fn two_gradient_tiles_meet_inside_a_glyph() {
    // In the bar of the second letter, on a pixel's edge and off it.
    for seam in [130.0_f32, 130.4] {
        let (left, right) = (Rect::new(seam - 400.0, 0.0, 400.0, 140.0), Rect::new(seam, 0.0, 400.0, 140.0));
        let list = [
            DisplayCommand::PushClip(Rect::new(-1000.0, -1000.0, 1000.0 + seam, 3000.0)),
            text(RED, BLUE, left),
            DisplayCommand::PopClip,
            DisplayCommand::PushClip(Rect::new(seam, -1000.0, 2000.0, 3000.0)),
            text(RED, BLUE, right),
            DisplayCommand::PopClip,
        ];
        let Some((mask, frame)) = frames(&list) else {
            eprintln!("SKIP two_gradient_tiles_meet_inside_a_glyph: no GPU adapter");
            return;
        };
        let mut beside = [0; 2];
        for (x, [r, g, b]) in ink(&mask, &frame) {
            let centre = x as f32 + 0.5;
            assert!(g <= 3, "a gap in the text at {x} (seam {seam}): {r} {g} {b}");
            let from_seam = centre - seam;
            let t = if from_seam < 0.0 { 1.0 + from_seam / 400.0 } else { from_seam / 400.0 };
            let want = [255.0 * (1.0 - t), 255.0 * t];
            if from_seam.abs() < 0.5 && seam.fract() != 0.0 {
                continue;
            }
            let close = |v: u8, w: f32| (v as f32 - w).abs() <= 4.0;
            assert!(close(r, want[0]) && close(b, want[1]), "at {x} (seam {seam}): {r} {g} {b}, not {want:?}");
            if from_seam.abs() < 8.0 {
                beside[(from_seam > 0.0) as usize] += 1;
            }
        }
        assert!(beside.iter().all(|n| *n > 20), "no ink beside the seam: {beside:?}");
    }
}

#[test]
fn gradient_text_is_cut_by_the_clip_around_it() {
    let list = [
        DisplayCommand::PushClip(Rect::new(0.0, 0.0, 130.0, 140.0)),
        text(RED, BLUE, page_wide()),
        DisplayCommand::PopClip,
    ];
    let Some((mask, frame)) = frames(&list) else {
        eprintln!("SKIP gradient_text_is_cut_by_the_clip_around_it: no GPU adapter");
        return;
    };
    let (mut kept, mut cut) = (0, 0);
    for (x, rgb) in ink(&mask, &frame) {
        if x < 130 {
            assert_ne!(rgb, [255; 3], "at {x}");
            kept += 1;
        } else {
            assert_eq!(rgb, [255; 3], "at {x}");
            cut += 1;
        }
    }
    assert!(kept > 100 && cut > 100, "{kept} {cut}");
}
