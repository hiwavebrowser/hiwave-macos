//! A frame navigated from inside, or by a target from anywhere in the page, and `srcdoc`: where each document
//! ends up. The answers are Chrome for Testing 148.0.7778.216's (tools/parity_oracle/frame_nav_cases.json, by
//! frame_page_log.mjs).

use super::*;
use crate::frame_env_tests::Page;

/// Rows we answer differently, each with why.
const DIFFERENT: &[(&str, &str)] = &[
    // Each document of a frame is a new window object: one kept from before a navigation is the old document's
    // (docs/design/CROSS_ORIGIN_FRAMES.md, slice 0).
    ("contentWindow survives a navigation", "false c false"),
];

#[test]
fn a_frame_goes_where_chrome_takes_it() {
    let cases: serde_json::Value = serde_json::from_str(include_str!("../../../../tools/parity_oracle/frame_nav_cases.json")).unwrap();
    let mut wrong = Vec::new();
    for case in cases["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut page = Page::open(case);
        page.settle();
        if let Some(run) = case["run"].as_str() {
            page.js(run);
            page.settle();
        }
        // What the page itself was asked to do is the app's to load.
        let asked = page.engine.take_script_navigation(page.view);
        if let Some(url) = &asked {
            assert!(name.contains("_top"), "{name}: the page was asked to go to {url}");
            page.rt.block_on(page.engine.load_url_yielding(page.view, Url::parse(url).unwrap())).unwrap();
        }
        // Asking is what sends a form of the page's to the frame it names.
        page.settle();
        let got = page.js(&format!("String({})", case["read"].as_str().unwrap()));
        let clean = |s: &str| s.replace(&format!(":{}", page.server.port), "").replace(":PORT", "");
        let want = DIFFERENT.iter().find(|(n, _)| *n == name).map_or(case["expect"].as_str().unwrap(), |(_, ours)| ours);
        if clean(&got) != clean(want) {
            wrong.push(format!("{name}\n  want {want}\n  got  {got}"));
        }
        // A form's POST is one POST.
        if name.contains("post") {
            let posts = page.server.served("/post");
            if posts.len() != 1 || !posts[0].head.starts_with("POST /post ") {
                wrong.push(format!("{name}: served {:?}", posts.iter().map(|r| r.head.lines().next().map(str::to_string)).collect::<Vec<_>>()));
            }
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// A `srcdoc` frame's `@font-face` sources are taken as its page takes its own: what the page may load works,
/// what it may not does not.
#[test]
fn a_srcdoc_frames_font_faces_follow_its_page() {
    const AHEM: &[u8] = include_bytes!("../../../rustkit-text/tests/fixtures/Ahem.ttf");
    let font = std::env::temp_dir().join(format!("rk-srcdoc-font-{}.ttf", std::process::id()));
    std::fs::write(&font, AHEM).unwrap();
    let path = font.display().to_string();
    let hex: String = AHEM.iter().map(|b| format!("{b:02x}")).collect();
    let width = |src: &str| {
        let doc = format!("<style>@font-face {{ font-family: q; src: url({src}) }} #e {{ font: 20px q, monospace }}</style><span id=e>iiii</span>");
        let case = serde_json::json!({
            "page": format!("<!doctype html><body><iframe id=f srcdoc='{doc}'></iframe></body>"),
            "routes": {"/ahem.ttf": ["font/ttf", format!("hex:{hex}")]},
        });
        let mut page = Page::open(&case);
        page.settle();
        page.js("String(f.contentDocument.getElementById('e').getBoundingClientRect().width)")
    };
    assert_eq!(width("/ahem.ttf"), "80");
    let missing = width("/none.ttf");
    assert_ne!(missing, "80");
    assert_eq!(width(&format!("file://{path}")), missing);
    assert_eq!(width(&path), missing);
    let _ = std::fs::remove_file(&font);
}
