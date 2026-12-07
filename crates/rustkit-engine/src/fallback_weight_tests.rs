//! FALLBACK-WEIGHT-500: a fallback face is matched at the requested
//! weight. Chrome for Testing 148 takes the cascade face's family and
//! matches the CSS weight in it (nearest Core Text weight trait), whatever
//! weight the primary resolved to: `500 24px sans-serif` Han is PingFang SC
//! Medium although Helvetica has no 500 (it resolves to Regular, and the
//! cascade under Regular gave PingFang Regular); Georgia/Times 500 Han is
//! Songti Bold, 800 Songti Black.
//!
//! Han characters advance the same at every PingFang weight, so the face
//! shows in the ink: the summed darkness of each span's box in the frame,
//! from Chrome's element boxes and screenshot (`(family, weight, ink,
//! Chrome's face)`), within 2% (one face to the next differs by 12% or
//! more). Each row is 48px high, so no glyph reaches another row's box
//! (RustKit's line box does not grow for a fallback face's extents yet).

use super::*;

const HAN: &str = "中文网页浏览";

const CASES: &[(&str, u16, f32, &str)] = &[
    ("sans-serif", 100, 446.2, "PingFangSC-Ultralight"),
    ("sans-serif", 200, 630.8, "PingFangSC-Thin"),
    ("sans-serif", 300, 806.7, "PingFangSC-Light"),
    ("sans-serif", 400, 1067.7, "PingFangSC-Regular"),
    ("sans-serif", 500, 1317.8, "PingFangSC-Medium"),
    ("sans-serif", 600, 1477.6, "PingFangSC-Semibold"),
    ("sans-serif", 700, 1477.6, "PingFangSC-Semibold"),
    ("sans-serif", 800, 1477.6, "PingFangSC-Semibold"),
    ("sans-serif", 900, 1477.6, "PingFangSC-Semibold"),
    ("Arial", 100, 446.2, "PingFangSC-Ultralight"),
    ("Arial", 200, 630.8, "PingFangSC-Thin"),
    ("Arial", 300, 806.7, "PingFangSC-Light"),
    ("Arial", 400, 1067.7, "PingFangSC-Regular"),
    ("Arial", 500, 1317.8, "PingFangSC-Medium"),
    ("Arial", 600, 1477.6, "PingFangSC-Semibold"),
    ("Arial", 700, 1477.6, "PingFangSC-Semibold"),
    ("Arial", 800, 1477.6, "PingFangSC-Semibold"),
    ("Arial", 900, 1477.6, "PingFangSC-Semibold"),
    ("Georgia", 100, 683.6, "STSongti-SC-Light"),
    ("Georgia", 200, 683.6, "STSongti-SC-Light"),
    ("Georgia", 300, 683.6, "STSongti-SC-Light"),
    ("Georgia", 400, 857.0, "STSongti-SC-Regular"),
    ("Georgia", 500, 1033.0, "STSongti-SC-Bold"),
    ("Georgia", 600, 1033.0, "STSongti-SC-Bold"),
    ("Georgia", 700, 1033.0, "STSongti-SC-Bold"),
    ("Georgia", 800, 1279.0, "STSongti-SC-Black"),
    ("Georgia", 900, 1279.0, "STSongti-SC-Black"),
    ("Times", 100, 683.6, "STSongti-SC-Light"),
    ("Times", 200, 683.6, "STSongti-SC-Light"),
    ("Times", 300, 683.6, "STSongti-SC-Light"),
    ("Times", 400, 857.0, "STSongti-SC-Regular"),
    ("Times", 500, 1033.0, "STSongti-SC-Bold"),
    ("Times", 600, 1033.0, "STSongti-SC-Bold"),
    ("Times", 700, 1033.0, "STSongti-SC-Bold"),
    ("Times", 800, 1279.0, "STSongti-SC-Black"),
    ("Times", 900, 1279.0, "STSongti-SC-Black"),
];

#[test]
fn a_fallback_face_takes_the_requested_weight() {
    let body: String = CASES
        .iter()
        .map(|(family, weight, _, _)| {
            format!("<div style='height:48px'><span style=\"font:{weight} 24px {family};white-space:pre\">{HAN}</span></div>")
        })
        .collect();
    let html = format!("<!doctype html><meta charset=utf-8><body style='margin:0;background:#fff;color:#000'>{body}");
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds::new(0, 0, 1280, 1800)).expect("view");
    engine.load_html(view, &html).expect("load");
    engine.render_view(view).expect("render");
    let rects = engine
        .execute_script(
            view,
            "Array.prototype.map.call(document.querySelectorAll('span'), function (s) { \
             var r = s.getBoundingClientRect(); return [r.x, r.y, r.width, r.height].join(','); }).join(' ')",
        )
        .expect("script");
    let rects = rects.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&rects).to_string();
    let path = std::env::temp_dir().join(format!("rustkit-fallback-weight-{}.ppm", std::process::id()));
    engine.capture_frame(view, path.to_str().unwrap()).expect("capture");
    let ppm = std::fs::read(&path).expect("frame");
    let _ = std::fs::remove_file(&path);
    // Binary PPM: "P6 <w> <h> <max>" and one whitespace, then RGB.
    let (mut fields, mut pos) = (Vec::new(), 0);
    while fields.len() < 4 {
        while ppm[pos].is_ascii_whitespace() {
            pos += 1;
        }
        let start = pos;
        while !ppm[pos].is_ascii_whitespace() {
            pos += 1;
        }
        fields.push(String::from_utf8_lossy(&ppm[start..pos]).to_string());
    }
    let width: usize = fields[1].parse().unwrap();
    let pixels = &ppm[pos + 1..];
    let ink = |x0: usize, y0: usize, x1: usize, y1: usize| -> f32 {
        let mut total = 0.0f32;
        for y in y0..y1 {
            for x in x0..x1 {
                let p = &pixels[(y * width + x) * 3..][..3];
                // Luminance as PIL's `convert('L')` reads it.
                let l = (p[0] as f32 * 299.0 + p[1] as f32 * 587.0 + p[2] as f32 * 114.0) / 1000.0;
                total += (255.0 - l.round()) / 255.0;
            }
        }
        total
    };
    let mut wrong = Vec::new();
    for ((family, weight, want, face), rect) in CASES.iter().zip(rects.split(' ')) {
        let r: Vec<f32> = rect.split(',').map(|v| v.parse().unwrap()).collect();
        let (x0, y0) = (r[0] as usize, r[1] as usize);
        let (x1, y1) = ((r[0] + r[2]) as usize + 1, (r[1] + r[3]) as usize + 1);
        let got = ink(x0, y0, x1, y1);
        if (got - want).abs() > want * 0.02 {
            wrong.push(format!("{family} {weight}: ink {got:.1}, Chrome {want} ({face})"));
        }
    }
    assert!(wrong.is_empty(), "fallback faces off Chrome's weight:\n{}", wrong.join("\n"));
}
