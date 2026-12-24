//! AVIF decode against Chrome 148's pixels.
//!
//! The files are drawn by docs/diagnostics/2026-12-24/avif/make_fixtures.py (no picture from a site);
//! `chrome-148.json` is what Chrome for Testing 148.0.7778.216 draws for each
//! (tools/parity_oracle/avif_log.mjs). Video sites serve their preview pictures as AVIF whatever the
//! request's `Accept` says; without a decoder every one failed as "Unknown image format".

use rustkit_codecs::{decode_any, Decoded};

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/fixtures/avif/{name}.avif", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn chrome() -> serde_json::Value {
    let path = format!("{}/tests/fixtures/avif/chrome-148.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

const FILES: [&str; 8] = ["basic", "alpha", "alpha_premul", "orient6", "orient2", "anim", "icc_p3", "tall"];

/// Where `avif_log.mjs` samples: block centres, or two rows of the tall strip.
fn points(name: &str) -> Vec<(usize, usize)> {
    if name == "tall" {
        vec![(8, 500), (8, 1500)]
    } else {
        vec![(16, 9), (48, 9), (16, 27), (48, 27)]
    }
}

/// The red test: each file decodes to Chrome's size and, at every sample, to Chrome's pixel within
/// 3 per channel (straight alpha; a transparent pixel's colour is not compared). Orientation
/// (`irot`, `imir`), alpha stored either way and an ICC profile all show in these numbers; a
/// sequence gives its first frame, as Chrome shows at load.
#[cfg(target_os = "macos")]
#[test]
fn avif_files_decode_to_chromes_pixels() {
    let chrome = chrome();
    assert_eq!(chrome["chrome"], "148.0.7778.216");
    for name in FILES {
        let want = &chrome[name];
        let img = match decode_any(&fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}")) {
            Decoded::Static(img) => img,
            Decoded::Animated(_) => panic!("{name}: AVIF decodes as a still"),
        };
        assert_eq!((u64::from(img.width()), u64::from(img.height())), (want["w"].as_u64().unwrap(), want["h"].as_u64().unwrap()), "{name}: size");
        for (i, (x, y)) in points(name).into_iter().enumerate() {
            let at = (y * img.width() as usize + x) * 4;
            let got = &img.data()[at..at + 4];
            let want: Vec<i64> = want["px"][i].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect();
            let channels = if want[3] == 0 { 3..4 } else { 0..4 };
            for c in channels {
                assert!((i64::from(got[c]) - want[c]).abs() <= 3, "{name} at ({x},{y}): got {got:?}, Chrome 148 {want:?}");
            }
        }
    }
}
