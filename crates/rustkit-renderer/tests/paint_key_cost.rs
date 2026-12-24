//! What a text command's glyph key costs with web fonts. Not a gate: it prints, and is run by hand on
//! two trees, `cargo test --profile parity -p rustkit-renderer --test paint_key_cost -- --ignored --nocapture`.
#![cfg(target_os = "macos")]

use rustkit_renderer::GlyphKey;
use rustkit_text::webfonts::{self, WebFontFace};
use std::time::Instant;

#[test]
#[ignore = "a measurement, run by hand"]
fn paint_key_cost() {
    let ahem = std::sync::Arc::new(include_bytes!("../../rustkit-text/tests/fixtures/Ahem.ttf").to_vec());
    let face = |family: &str, unicode_range: Vec<(u32, u32)>| WebFontFace {
        family: family.into(),
        weight: 400,
        italic: false,
        weights: None,
        stretches: None,
        variations: Vec::new(),
        data: ahem.clone(),
        wanted: None,
        unicode_range,
    };
    // A CJK family as Google Fonts serves it: about 100 subsets of about 60 ranges.
    let subset = |i: u32| (0..60).map(|k| (0x4E00 + i + k * 311, 0x4E00 + i + k * 311 + 1)).collect();
    let mut faces: Vec<WebFontFace> = (0..100).map(|i| face("Cjk", subset(i * 3))).collect();
    faces.push(face("Latin", vec![(0, 0xFF)]));
    webfonts::clear();
    webfonts::install("paint-key-cost", &faces);
    for list in ["Helvetica", "Latin, sans-serif", "Latin, Cjk, sans-serif"] {
        let started = Instant::now();
        let n = 20_000;
        let mut seen = 0u64;
        for _ in 0..n {
            seen ^= std::hint::black_box(GlyphKey::web_face_for(std::hint::black_box(list), 400, 0));
        }
        println!("COST key {list}: {:.0} ns/command ({seen})", started.elapsed().as_secs_f64() * 1e9 / n as f64);
    }
    webfonts::clear();
}
