//! CARET-ONE-RUN: a text field's caret, selection and painted glyphs come
//! from one measurement. The caret used to be placed by
//! `measure_run_width`: one CTFont for the whole value (the first family in
//! the list that exists, weight 400, no per-character fallback), while the
//! glyphs are painted per character in the face and weight the run asks
//! for. Wherever the two disagree the caret drifts from the last typed
//! letter, a little more with every character (Pete's hand test 12-06;
//! ZeuzGb's live probe: youtube -0.645 px/char, x +0.889, bestbuy -0.172).
//!
//! Each case draws a focused `TextInput` and compares the caret's x with
//! the painted pen after the same characters (the end of the last glyph's
//! advance): the gap must be 0, within 0.5 px, at 1, 20, 40 and 60
//! characters. The GPU tests skip, loudly, where no adapter exists.

use super::*;

const VIEW_W: u32 = 1400;
const VIEW_H: u32 = 80;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

/// Sixty characters, wide and narrow mixed (`W`, `i`, digits, space).
const LATIN: &str = "WiWi quick brown fox jumps over the lazy dog 0123456789 WiWi";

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
            label: Some("text input caret test device"),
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

fn field(value: &str, family: &str, weight: u16, size: f32, caret: usize) -> DisplayCommand {
    DisplayCommand::TextInput {
        rect: Rect::new(10.0, 10.0, 1380.0, size * 2.0),
        value: value.to_string(),
        placeholder: String::new(),
        font_size: size,
        text_color: Color::new(0, 0, 0, 1.0),
        placeholder_color: Color::new(117, 117, 117, 1.0),
        background_color: Color::new(255, 255, 255, 1.0),
        border_color: Color::new(118, 118, 118, 1.0),
        border_width: 2.0,
        focused: true,
        caret_position: Some(caret),
        font_family: family.to_string(),
        font_weight: weight,
        padding: [1.0, 2.0, 1.0, 2.0],
        kind: rustkit_layout::TextControlKind::Text,
        selection: None,
    }
}

/// `caret x - painted pen` after the first `n` characters of `value`, the
/// caret at `n` in the whole value.
fn gap(r: &mut Renderer, value: &str, family: &str, weight: u16, size: f32, n: usize) -> f32 {
    r.caret_probe.clear();
    r.process_command(&field(value, family, weight, size, n));
    let caret = *r.caret_probe.last().expect("a caret");
    let pen = r.pen_probe[n - 1];
    caret - pen
}

/// The gaps at 1, 20, 40 and 60 characters (or the value's length).
fn gaps(r: &mut Renderer, value: &str, family: &str, weight: u16, size: f32) -> Vec<(usize, f32)> {
    let len = value.chars().count();
    [1, 20, 40, 60]
        .into_iter()
        .map(|n| n.min(len))
        .map(|n| (n, gap(r, value, family, weight, size, n)))
        .collect()
}

fn check(label: &str, got: Vec<(usize, f32)>, wrong: &mut Vec<String>) {
    if got.iter().any(|(_, g)| g.abs() > 0.5) {
        wrong.push(format!("{label}: {got:?}"));
    }
}

/// A family of two `@font-face` subsets, the first one without Latin
/// (Coptic), as a Google Fonts css2 sheet lists cyrillic-ext first: the
/// registry's lookup answers the first face for every character.
fn install_subset_family() -> bool {
    let read = |p: &str| std::fs::read(p).ok().map(Arc::new);
    let (Some(coptic), Some(latin)) = (
        read("/System/Library/Fonts/Supplemental/NotoSansCoptic-Regular.ttf"),
        read("/System/Library/Fonts/Supplemental/Arial.ttf"),
    ) else {
        return false;
    };
    let face = |data: Arc<Vec<u8>>| rustkit_text::webfonts::WebFontFace {
        family: "SubsetSans".to_string(),
        weight: 400,
        italic: false,
        data,
    };
    rustkit_text::webfonts::install("caret-subsets", &[face(coptic), face(latin)]) == 2
}

#[test]
fn the_caret_sits_at_the_painted_end_of_the_typed_text() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP: no GPU adapter");
        return;
    };
    let mut r = Renderer::new(gpu.device.clone(), gpu.queue.clone(), FORMAT).expect("renderer");
    r.set_viewport_size(VIEW_W, VIEW_H);
    let mut wrong = Vec::new();

    // Cause B: the measure ignored font-weight.
    check("Arial 700 16px", gaps(&mut r, LATIN, "Arial", 700, 16.0), &mut wrong);
    check("system-ui 600 16px", gaps(&mut r, LATIN, "system-ui", 600, 16.0), &mut wrong);
    // Cause C: the first family lacks the glyphs.
    check("'Geeza Pro' 17px", gaps(&mut r, LATIN, "'Geeza Pro', sans-serif", 400, 17.0), &mut wrong);
    // CJK and emoji in a Latin font: per-character fallback faces.
    let mixed = "abc 漢字かな 😀 def 中文 ✓ → ghi 日本語テキスト 🎉 jkl mno pqr stu vwx yz 0123";
    check("mixed Helvetica Neue 14px", gaps(&mut r, mixed, "Helvetica Neue", 400, 14.0), &mut wrong);
    check("mixed system-ui 16px", gaps(&mut r, mixed, "system-ui", 400, 16.0), &mut wrong);
    // Cause D's size: the default control font size.
    check("sans-serif 13.333px", gaps(&mut r, LATIN, "sans-serif", 400, 13.333), &mut wrong);
    check("system-ui 700 13.333px", gaps(&mut r, LATIN, "system-ui", 700, 13.333), &mut wrong);
    // Cause A: a web font of unicode-range subsets, Latin not first.
    if install_subset_family() {
        check("SubsetSans 17px", gaps(&mut r, LATIN, "SubsetSans, sans-serif", 400, 17.0), &mut wrong);
        rustkit_text::webfonts::clear();
    } else {
        eprintln!("SKIP SubsetSans: system font files not found");
    }
    // Mid-text: the caret after "café" (4 characters) of a longer value.
    let mid = gap(&mut r, "café au lait", "Arial", 400, 16.0, 4);
    if mid.abs() > 0.5 {
        wrong.push(format!("mid-text after é: {mid}"));
    }

    assert!(wrong.is_empty(), "caret off the painted end:\n{}", wrong.join("\n"));
}

/// The selection highlight is measured as the caret is: it ends where the
/// glyphs of the selected characters end.
#[test]
fn the_selection_ends_at_the_painted_end_of_the_selected_text() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP: no GPU adapter");
        return;
    };
    let mut r = Renderer::new(gpu.device.clone(), gpu.queue.clone(), FORMAT).expect("renderer");
    r.set_viewport_size(VIEW_W, VIEW_H);
    let mut cmd = field(LATIN, "Arial", 700, 16.0, 40);
    if let DisplayCommand::TextInput { selection, .. } = &mut cmd {
        *selection = Some((20, 40));
    }
    r.selection_probe.clear();
    r.process_command(&cmd);
    let pen = (r.pen_probe[19], r.pen_probe[39]);
    let highlight: Vec<(f32, f32)> = r.selection_probe.iter().map(|q| (q.x, q.x + q.width)).collect();
    assert_eq!(highlight.len(), 1, "{highlight:?}");
    let (x0, x1) = highlight[0];
    assert!(
        (x0 - pen.0).abs() <= 0.5 && (x1 - pen.1).abs() <= 0.5,
        "highlight {x0}..{x1}, painted {:?}",
        pen
    );
}

/// The shared measure the engine's click-to-caret uses
/// (`text_control_advances`, no GPU) is the advance paint's glyph atlas
/// gives each character, for every case above.
#[test]
fn the_shared_control_measure_is_the_painted_advance() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP: no GPU adapter");
        return;
    };
    let mut r = Renderer::new(gpu.device.clone(), gpu.queue.clone(), FORMAT).expect("renderer");
    r.set_viewport_size(VIEW_W, VIEW_H);
    let mixed = "abc 漢字かな 😀 def 中文 ✓ → ghi";
    let black = Color::new(0, 0, 0, 1.0);
    for (text, family, weight, size) in [
        (LATIN, "Arial", 700, 16.0),
        (LATIN, "system-ui", 600, 13.333),
        (LATIN, "'Geeza Pro', sans-serif", 400, 17.0),
        (mixed, "Helvetica Neue", 400, 14.0),
        (mixed, "system-ui", 400, 16.0),
    ] {
        let painted = r.text_pen_advances(text, 12.0, black, size, family, weight, 0);
        let shared = text_control_advances(text, 12.0, black, size, family, weight);
        assert_eq!(painted, shared, "{family} {weight} {size}px");
    }
}
