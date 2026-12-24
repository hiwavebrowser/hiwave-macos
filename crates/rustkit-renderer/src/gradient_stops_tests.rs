//! The colour a gradient takes from its list of stops. No adapter needed: the bake is computed on the CPU.

use super::*;
use rustkit_css::{ColorStop, GradientDirection};
use rustkit_layout::BorderRadius;

/// `c0 0 10%, c1 0 20%, ...`: a common way to write slices. The positions go back
/// to 0 for each one, and each colour starts where the one before it ends.
#[test]
fn a_slice_written_from_zero_keeps_its_colour() {
    let colour = |k: u8| Color::from_rgb(k * 20, 255 - k * 20, 100);
    let stops: Vec<ColorStop> = (0..10u8)
        .flat_map(|k| [(k, 0.0), (k, f32::from(k + 1) / 10.0)])
        .map(|(k, at)| ColorStop::with_percent(colour(k), at))
        .collect();
    let bake = gradient_bake::bake(
        gradient_bake::Spec::Linear { direction: GradientDirection::ToRight },
        Rect::new(0.0, 0.0, 100.0, 10.0),
        &stops,
        false,
        BorderRadius::default(),
        None,
    );
    assert_eq!((bake.cols, bake.rows), (100, 1));
    let pixel = |x: usize| bake.rgba[x * 4..x * 4 + 4].to_vec();
    let single = |c: Color| vec![c.r, c.g, c.b, 255];
    for k in 0..10u8 {
        let x = usize::from(k) * 10 + 5;
        assert_eq!(pixel(x), single(colour(k)), "slice {k} at x {x}");
    }
}

/// Looking a colour up for many positions gives what the plain walk over the stops gives.
#[test]
fn the_skip_to_a_pair_of_stops_changes_no_colour() {
    let colour = |i: usize| rustkit_css::ColorF32::new((i * 37 % 100) as f32 / 100.0, (i * 61 % 100) as f32 / 100.0, 0.5, 1.0);
    let lists: [Vec<f32>; 8] = [
        (0..200).map(|i| i as f32 / 199.0).collect(),
        (0..200).map(|i| (i / 4) as f32 / 49.0).collect(),
        (0..20).map(|i| 0.3 + i as f32 / 60.0).collect(),
        (0..20).map(|i| if i % 2 == 0 { 0.0 } else { (i + 1) as f32 / 20.0 }).collect(),
        (0..20).rev().map(|i| i as f32 / 19.0).collect(),
        (0..20).map(|i| if i == 9 { f32::NAN } else { i as f32 / 19.0 }).collect(),
        vec![0.0, 0.5, 0.2, 1.0],
        vec![0.4],
    ];
    for (n, places) in lists.iter().enumerate() {
        let stops: Vec<_> = places.iter().enumerate().map(|(i, p)| (*p, colour(i))).collect();
        let color_at = Renderer::color_along(&stops);
        let between = (-100..=1100).map(|i| i as f32 / 1000.0);
        for t in between.chain(places.iter().copied()).chain([f32::NAN, f32::INFINITY]) {
            assert_eq!(color_at(t), Renderer::interpolate_color_f32(&stops, t), "list {n} at {t}");
        }
    }
    assert_eq!(Renderer::color_along(&[])(0.5), rustkit_css::ColorF32::TRANSPARENT);
}
