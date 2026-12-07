//! KANA-FALLBACK-ADVANCE: the advance of a CJK, hangul or Thai character
//! that `system-ui` or `sans-serif` falls back for. Chrome takes the face
//! from the primary font's own cascade list, so `system-ui` kana are
//! `.CJK Symbols Fallback SC`, kanji `.PingFang UI Text SC`, Thai
//! `.ThonburiUI`; `sans-serif` (Helvetica) kana are Hiragino Sans.
//! Expected advances (px per character at 16px, ten in a row) from Chrome
//! for Testing 148.0.7778.216, with the face it reported
//! (`CSS.getPlatformFontsForNode`).
//!
//! Not here: `sans-serif` kanji (PingFang SC) is 16.3203 in Chrome, 16.0
//! in RustKit. Chrome measures PingFang from its variable master (Core
//! Text's at wght 400.01 gives 16.32, and its Latin within 0.006 of
//! Chrome's), where Core Text snaps wght 400 to the static Regular face;
//! that is every PingFang SC run, primary too (PINGFANG-VARIABLE-MASTER).

use super::*;

const CASES: &[(&str, char, f32, &str)] = &[
    ("system-ui", 'か', 15.7141, ".CJKSymbolsFallbackSC"),
    ("system-ui", 'カ', 15.7141, ".CJKSymbolsFallbackSC"),
    ("system-ui", '漢', 15.8766, ".PingFangUITextSC-Regular"),
    ("system-ui", '한', 13.8406, ".AppleSDGothicNeoI-Regular"),
    ("system-ui", 'ก', 9.6937, ".ThonburiUI-Regular"),
    ("system-ui", 'a', 8.5156, ".SFNS-Regular"),
    ("sans-serif", 'か', 16.0, "HiraginoSans-W3"),
    ("sans-serif", 'カ', 16.0, "HiraginoSans-W3"),
    ("sans-serif", '한', 13.8406, "AppleSDGothicNeo-Regular"),
    ("sans-serif", 'ก', 9.6, "Thonburi"),
    ("sans-serif", 'a', 8.8984, "Helvetica"),
];

#[test]
fn fallback_characters_advance_as_in_chrome() {
    let body: String = CASES
        .iter()
        .enumerate()
        .map(|(i, (family, c, _, _))| {
            let run: String = std::iter::repeat_n(*c, 10).collect();
            format!("<div><span id=s{i} style='font:16px {family};white-space:pre'>{run}</span></div>")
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
             return s.getBoundingClientRect().width / 10; }).join(' ')",
        )
        .expect("script");
    let got = value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value);
    let widths: Vec<f32> = got.split(' ').map(|w| w.parse().unwrap_or(-1.0)).collect();
    let mut wrong = Vec::new();
    for ((family, c, want, face), ours) in CASES.iter().zip(&widths) {
        if (ours - want).abs() > 0.01 {
            wrong.push(format!("{family} {c}: {ours:.4}, Chrome {want} ({face})"));
        }
    }
    assert!(wrong.is_empty(), "fallback advances differ from Chrome:\n{}", wrong.join("\n"));
}
