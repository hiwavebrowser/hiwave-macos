//! What outlines filled with a gradient cost to draw.

use super::scroll_cost_tests::{draw, gpu, renderer};
use super::*;
use rustkit_layout::{path_data::Segment, PathPaint, PathShape};

const W: f32 = 1024.0;
const H: f32 = 768.0;

/// Bars with slanted sides over the whole view, one every 12 px: each of its 3,072 tiles has an edge.
fn bars() -> Arc<PathShape> {
    let n = (W / 12.0) as usize;
    let points = (0..n).flat_map(|i| [(i as f32 * 12.0, 0.0), (i as f32 * 12.0 + 6.5, H)]).chain([(W, 0.0)]);
    Arc::new(PathShape::new(vec![points.map(Segment::Line).collect()], false, false).expect("a shape"))
}

/// A radial gradient's grid, its columns from the left, each from the top.
fn grid() -> PathPaint {
    let (w, h) = (W / 64.0 + 0.1, H / 64.0 + 0.1);
    let cell = |i: usize| {
        let (x, y) = ((i / 64) as f32 * w, (i % 64) as f32 * h);
        (vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)], vec![Color::new((i % 251) as u8, (i / 64) as u8, 9, 1.0); 4])
    };
    PathPaint::Bands { along: (0.0, 1.0), bands: (0..64 * 64).map(cell).collect() }
}

/// A linear gradient at 45 degrees with as many bands as one can have.
fn slanted() -> PathPaint {
    let w = (W + H) / 512.0;
    let band = |i: usize| {
        let x = i as f32 * w - H;
        (vec![(x, 0.0), (x + w, 0.0), (x + w + H, H), (x + H, H)], vec![Color::new((i % 251) as u8, (i / 251) as u8, 9, 1.0); 4])
    };
    let half = std::f32::consts::FRAC_1_SQRT_2;
    PathPaint::Bands { along: (half, -half), bands: (0..512).map(band).collect() }
}

#[test]
fn a_piece_looks_at_the_gradient_bands_it_touches() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP: no GPU adapter");
        return;
    };
    let shape = bars();
    for (name, paint, bands, most) in [("grid", grid(), 4096, 8), ("slanted", slanted(), 512, 14)] {
        let mut r = renderer(&gpu);
        let list = vec![DisplayCommand::FillPath { shape: shape.clone(), paint: paint.clone() }; 4];
        draw(&gpu, &mut r, &list, (0.0, 0.0));
        let tests = r.last_frame_stats().path_band_tests;
        assert!(tests <= 4 * (bands + most * 3_072), "{name}: {tests} for 4 outlines");
        // However many there are, a frame has only so much for them.
        let list = vec![list[0].clone(); 400];
        draw(&gpu, &mut r, &list, (0.0, 0.0));
        let tests = r.last_frame_stats().path_band_tests;
        assert!(tests <= 2_200_000, "{name}: {tests} for 400 outlines");
    }
}
