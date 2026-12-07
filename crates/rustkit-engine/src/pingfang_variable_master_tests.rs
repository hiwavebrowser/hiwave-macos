//! PINGFANG-VARIABLE-MASTER: PingFang text advances as in Chrome.
//! `CTFontCreateWithName` gives PingFang's named instances the static
//! faces' advances (1em a Han character); Chrome (Skia) builds the face
//! from the font file, whose instances advance 0.32px more per character
//! at 16px. Ink is the same either way: only positions move.
//!
//! Span widths from Chrome for Testing 148.0.7778.216: 13 Han characters
//! and 26 Latin ones, the family named and reached as a fallback; system-ui
//! (`.PingFangUIDisplaySC`, not affected) as a guard.

use super::*;

const HAN: &str = "中文网页浏览器测试汉字排版";
const LATIN: &str = "Hamburgefonstiv 0123456789";

#[test]
fn pingfang_text_advances_as_in_chrome() {
    // (family, weight, size, text, Chrome width)
    let cases: &[(&str, u16, u32, &str, f32)] = &[
        ("'PingFang SC'", 400, 16, HAN, 212.171875),
        ("'PingFang SC'", 400, 16, LATIN, 231.484375),
        ("'PingFang SC'", 500, 16, HAN, 212.171875),
        ("'PingFang SC'", 500, 16, LATIN, 235.21875),
        ("'PingFang SC'", 600, 16, HAN, 212.171875),
        ("'PingFang SC'", 600, 16, LATIN, 242.265625),
        ("sans-serif", 400, 16, HAN, 212.171875),
        ("system-ui", 400, 16, HAN, 206.390625),
        ("'PingFang SC'", 400, 24, HAN, 316.0625),
        ("'PingFang SC'", 400, 24, LATIN, 342.84375),
        ("'PingFang SC'", 500, 24, HAN, 316.0625),
        ("'PingFang SC'", 500, 24, LATIN, 348.46875),
        ("'PingFang SC'", 600, 24, HAN, 316.0625),
        ("'PingFang SC'", 600, 24, LATIN, 359.03125),
        ("sans-serif", 400, 24, HAN, 316.0625),
        ("system-ui", 400, 24, HAN, 297.046875),
    ];
    let body: String = cases
        .iter()
        .map(|(family, weight, size, text, _)| {
            format!("<div><span style=\"font:{weight} {size}px {family};white-space:pre\">{text}</span></div>")
        })
        .collect();
    let html = format!("<!doctype html><meta charset=utf-8><body style='margin:0'>{body}");
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 1280, 800)).expect("view");
    engine.load_html(id, &html).expect("load");
    let value = engine
        .execute_script(
            id,
            "Array.prototype.map.call(document.querySelectorAll('span'), function (s) { \
             return s.getBoundingClientRect().width; }).join(' ')",
        )
        .expect("script");
    let got = value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value);
    let widths: Vec<f32> = got.split(' ').map(|w| w.parse().unwrap_or(-1.0)).collect();
    let mut wrong = Vec::new();
    for ((family, weight, size, text, want), ours) in cases.iter().zip(&widths) {
        let chars = text.chars().count() as f32;
        if (ours - want).abs() > 0.01 * chars {
            let kind = if *text == HAN { "Han" } else { "Latin" };
            wrong.push(format!("{family} {weight} {size}px {kind}: {ours:.4}, Chrome {want}"));
        }
    }
    assert!(wrong.is_empty(), "PingFang widths off Chrome's:\n{}", wrong.join("\n"));
}
