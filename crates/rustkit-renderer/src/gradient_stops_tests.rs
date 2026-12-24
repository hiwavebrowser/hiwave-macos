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
