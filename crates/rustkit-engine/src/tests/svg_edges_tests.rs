//! The edges of filled SVG shapes, against Chrome for Testing 148.0.7778.216's pixels from the same pages
//! (`tools/parity_oracle/svg_edges_log.mjs`, output `svg_edges_cases.json`; its header says which Chrome flag
//! the recording must leave out).
//!
//! Chrome has two rules. A path whose box fits in 32x32 device px gets each pixel's area inside it; a larger
//! one gets 4 samples a pixel, so its edge pixels come in quarters. Circles, ellipses and rects have fine
//! greys at any size.

use super::*;

const W: u32 = 160;
const H: u32 = 120;

#[derive(serde::Deserialize)]
struct Case {
    name: String,
    svg: String,
    rows: Vec<String>,
}

#[derive(serde::Deserialize)]
struct Oracle {
    chrome: String,
    without_flag: String,
    cases: Vec<Case>,
}

fn oracle() -> Oracle {
    let oracle: Oracle =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/svg_edges_cases.json")).expect("the cases");
    assert!(oracle.chrome.starts_with("148.0.7778.216"), "pinned Chrome, got {}", oracle.chrome);
    assert_eq!(oracle.without_flag, "--disable-field-trial-config");
    oracle
}

/// The green channel of the view's frame, row by row.
fn frame(svg: &str) -> Vec<u8> {
    let html = format!(
        "<!DOCTYPE html><html><head><style>html,body{{margin:0;background:#fff}}svg{{display:block}}</style></head>\
         <body><svg width=\"{W}\" height=\"{H}\">{svg}</svg></body></html>"
    );
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: W, height: H }).expect("view");
    engine.load_html(view, &html).expect("load_html");
    let viewhost_id = engine.views[&view].viewhost_id;
    let list = engine.views[&view].display_list.clone().expect("display list");
    let path =
        std::env::temp_dir().join(format!("rustkit-svg-edges-{}-{:?}.ppm", std::process::id(), std::thread::current().id()));
    let presenter = engine.presenter.as_mut().expect("presenter");
    presenter.draw_scrolled(viewhost_id, &list, (0.0, 0.0), Some(path.to_str().unwrap())).expect("capture");
    let ppm = std::fs::read(&path).expect("frame");
    let _ = std::fs::remove_file(&path);
    let pixels = (W * H) as usize;
    ppm[ppm.len() - pixels * 3..].chunks_exact(3).map(|p| p[1]).collect()
}

/// What a case may differ by over its edge pixels: the mean, and any one of them.
///
/// Straight edges are Chrome's own numbers, to rounding for a large path. A curve is not: Chrome flattens it
/// with chords of its own, which moves a small one by up to a quarter of a pixel here and there.
fn allowed(name: &str) -> (f32, i32) {
    match name {
        "small_word" | "small_word_offset" => (12.0, 75),
        "small_ring_evenodd" | "small_ring_nonzero" => (6.0, 24),
        // The outline is kept to 1/256 px, so a line that passes through a sample can land on its other side.
        "large_ring" | "zoom_1_5" => (2.0, 64),
        // Two large paths that share an edge: Chrome keeps both paths' samples until the frame is done, so
        // they add up to a full pixel. Ours are blended one after the other, which leaves up to a quarter.
        "large_shared_edge" => (64.0, 64),
        "circle" | "small_circle" | "ellipse" => (5.0, 16),
        // Chrome gives a rect's corner pixel the smaller of its two sides' coverage, not the product.
        "rect_fraction" => (2.0, 50),
        // The gradient's own colour differs by a level or two as well.
        "small_radial" => (6.0, 24),
        n if n.starts_with("small") || n == "side_32" || n == "side_31_8_across_33_px" || n == "zoom_1_25" => (4.0, 14),
        _ => (1.0, 4),
    }
}

#[test]
fn the_edges_of_filled_shapes_are_chromes() {
    let mut wrong = Vec::new();
    for case in oracle().cases {
        let ours = frame(&case.svg);
        let (mut edges, mut sum, mut worst) = (0, 0, (0, 0, 0, 0, 0));
        for (y, row) in case.rows.iter().enumerate() {
            for x in 0..row.len() / 2 {
                let theirs = i32::from_str_radix(&row[2 * x..2 * x + 2], 16).expect("hex");
                let mine = ours[y * W as usize + x] as i32;
                let off = (mine - theirs).abs();
                if off > worst.0 {
                    worst = (off, x, y, theirs, mine);
                }
                if off > 0 || (theirs != 255 && theirs != 0) {
                    edges += 1;
                    sum += off;
                }
            }
        }
        let mean = sum as f32 / edges.max(1) as f32;
        let (most_mean, most) = allowed(&case.name);
        let line = format!(
            "{}: {edges} edge pixels, mean {mean:.1} (at most {most_mean}), worst {} (at most {most}) at ({}, {}): Chrome {}, ours {}",
            case.name, worst.0, worst.1, worst.2, worst.3, worst.4
        );
        eprintln!("{line}");
        if mean > most_mean || worst.0 > most {
            wrong.push(line);
        }
    }
    assert!(wrong.is_empty(), "{} cases:\n{}", wrong.len(), wrong.join("\n"));
}
