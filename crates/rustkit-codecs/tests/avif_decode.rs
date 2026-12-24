//! AVIF decode against Chrome 148's pixels.
//!
//! The files are drawn by docs/diagnostics/2026-12-24/avif/make_fixtures.py (no picture from a site);
//! `chrome-148.json` is what Chrome for Testing 148.0.7778.216 draws for each
//! (tools/parity_oracle/avif_log.mjs). Video sites serve their preview pictures as AVIF whatever the
//! request's `Accept` says; without a decoder every one failed as "Unknown image format".

// The pixel checks run on macOS only; elsewhere their helpers are unused.
#![cfg_attr(not(target_os = "macos"), allow(dead_code, unused_imports))]

use rustkit_codecs::{avif_dimensions, decode_any, decode_avif, detect_format, Decoded, ImageFormat, avif_decoded};

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/fixtures/avif/{name}.avif", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn chrome() -> serde_json::Value {
    let path = format!("{}/tests/fixtures/avif/chrome-148.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

const FILES: [&str; 10] = ["basic", "alpha", "alpha_premul", "orient6", "orient2", "anim", "icc_p3", "tall", "deep10", "trail8"];

/// Where `avif_log.mjs` samples: block centres, or two rows of the tall strip.
fn points(name: &str) -> Vec<(usize, usize)> {
    if name == "tall" {
        vec![(8, 500), (8, 1500)]
    } else {
        vec![(16, 9), (48, 9), (16, 27), (48, 27)]
    }
}

#[test]
fn every_fixture_is_sniffed_as_avif() {
    for name in FILES {
        assert_eq!(detect_format(&fixture(name)), Some(ImageFormat::Avif), "{name}");
    }
}

/// Decoded here; `alpha_premul` is not (below).
const DECODED: [&str; 9] = ["basic", "alpha", "orient6", "orient2", "anim", "icc_p3", "tall", "deep10", "trail8"];

/// The red test: each file decodes to Chrome's size and, at every sample, to Chrome's pixel within
/// 3 per channel, colour compared premultiplied (a transparent pixel's colour is not compared).
/// ImageIO's draw stores colour premultiplied and truncates: at alpha 64 one premultiplied level
/// is 4 straight (macOS 27.3.1 gives blue 253 at alpha 64, drawn as 63, read back as 251; Chrome
/// 255). Opaque pixels are compared as they are. Orientation
/// (`irot`, `imir`), alpha, 10 bit, an ICC profile and bytes after the last box all show in these
/// numbers; a sequence gives its first frame, as Chrome shows at load.
#[cfg(target_os = "macos")]
#[test]
fn avif_files_decode_to_chromes_pixels() {
    let chrome = chrome();
    assert_eq!(chrome["chrome"], "148.0.7778.216");
    for name in DECODED {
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
            // Colour at its own alpha, rounded as one 8-bit premultiplied level; alpha as it is.
            let premul = |v: i64, a: i64| if a == 255 { v } else { (v * a + 127) / 255 };
            for c in channels {
                let (g, w) = if c == 3 {
                    (i64::from(got[3]), want[3])
                } else {
                    (premul(i64::from(got[c]), i64::from(got[3])), premul(want[c], want[3]))
                };
                assert!((g - w).abs() <= 3, "{name} at ({x},{y}): got {got:?}, Chrome 148 {want:?}");
            }
        }
    }
}

/// A difference from Chrome, stated: Chrome 148 shows `alpha_premul.avif` (colour stored
/// premultiplied, a `prem` reference) as `alpha.avif`; ImageIO gives no image for it, or a white
/// one, by macOS version. It is refused, so the page shows a broken picture as before.
#[test]
fn premultiplied_alpha_is_refused() {
    assert!(decode_avif(&fixture("alpha_premul"), 1 << 28).is_err());
    assert!(avif_dimensions(&fixture("alpha_premul")).is_err());
    assert_eq!(chrome()["alpha_premul"]["px"][1][3], 128, "Chrome shows it");
}

#[cfg(target_os = "macos")]
#[test]
fn the_size_is_known_before_decoding_and_the_limit_holds() {
    assert_eq!(avif_dimensions(&fixture("basic")).unwrap(), (64, 36));
    assert_eq!(avif_dimensions(&fixture("orient6")).unwrap(), (64, 36), "after its rotation");
    assert_eq!(avif_dimensions(&fixture("tall")).unwrap(), (16, 2000));
    assert!(decode_avif(&fixture("tall"), 16 * 2000).is_ok());
    assert!(decode_avif(&fixture("tall"), 16 * 2000 - 1).is_err(), "one pixel over the limit");
}

/// Broken files give an error, never a panic, and nothing but an AVIF reaches the system decoder.
#[test]
fn broken_and_foreign_files_are_refused_cleanly() {
    let basic = fixture("basic");
    let mut cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", Vec::new()),
        ("the header only", basic[..32].to_vec()),
        ("half the file", basic[..basic.len() / 2].to_vec()),
        ("all but the last byte", basic[..basic.len() - 1].to_vec()),
    ];
    // The header, then noise.
    let mut noise = basic[..32].to_vec();
    let mut seed = 0x2545_f491_u32;
    noise.extend((0..4000).map(|_| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as u8
    }));
    cases.push(("noise after the header", noise));
    // `ispe` says 4096x4096, then 16384x16384 (past the one-pixel probe's bound); the coded
    // picture is 64x36. Refused in the draw, the large one before its buffer is made.
    for (what, side) in [("a false size", [0, 0, 0x10, 0]), ("a false size past the probe bound", [0, 0, 0x40, 0])] {
        let mut wrong = basic.clone();
        let at = wrong.windows(4).position(|w| w == b"ispe").expect("an ispe box") + 8;
        wrong[at..at + 4].copy_from_slice(&side);
        wrong[at + 4..at + 8].copy_from_slice(&side);
        cases.push((what, wrong));
    }
    for (what, bytes) in &cases {
        assert!(decode_avif(bytes, 1 << 28).is_err(), "{what}");
    }
    // A PNG is never handed to the AVIF path.
    let png = rustkit_codecs::encode_png(1, 1, &[1, 2, 3, 255]).unwrap();
    assert!(decode_avif(&png, 1 << 28).is_err());
    assert!(avif_dimensions(&png).is_err());
}

/// Bytes after the last whole box are left alone, as Chrome 148 does (`trail8` in chrome-148.json):
/// the picture is the same, whatever the extra bytes are.
#[cfg(target_os = "macos")]
#[test]
fn bytes_after_the_last_box_are_ignored() {
    let basic = fixture("basic");
    let want = decode_avif(&basic, 1 << 28).unwrap();
    for extra in [&[0u8; 3][..], &[0u8; 8][..], b"trailing junk"] {
        let got = decode_avif(&[basic.as_slice(), extra].concat(), 1 << 28).unwrap_or_else(|e| panic!("{extra:?}: {e}"));
        assert_eq!(got.data(), want.data(), "{extra:?}");
    }
}

#[cfg(not(target_os = "macos"))]
#[test]
fn off_macos_avif_is_unsupported_as_before() {
    assert!(!avif_decoded());
    assert!(matches!(decode_any(&fixture("basic")), Err(rustkit_codecs::CodecError::Unsupported(ImageFormat::Avif))));
}

#[cfg(target_os = "macos")]
#[test]
fn macos_decodes_avif() {
    // The runners are macOS 13 or later, where ImageIO lists AVIF.
    assert!(avif_decoded());
}
