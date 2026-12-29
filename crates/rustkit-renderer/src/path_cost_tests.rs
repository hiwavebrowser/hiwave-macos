//! What outlines filled with a gradient cost to draw.

use super::scroll_cost_tests::{draw, gpu, renderer, text};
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
        assert!(tests <= 290_000, "{name}: {tests} for 400 outlines");
    }
}

/// Shape `i` of a page where every shape turns, as frame `frame` has it: a square or a curved leaf, 30 to 70 px.
fn turning(i: usize, frame: usize) -> Arc<PathShape> {
    let side = 30.0 + (i * 7 % 41) as f32;
    let (sin, cos) = ((i * 31 + frame * 3) as f32).to_radians().sin_cos();
    let (x, y) = (40.0 + (i % 21) as f32 * 45.0, 40.0 + (i / 21 % 16) as f32 * 43.0);
    let at = |u: f32, v: f32| (x + side * (u * cos - v * sin), y + side * (u * sin + v * cos));
    let square = i % 2 == 0;
    let outline = if square {
        [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)].map(|(u, v)| Segment::Line(at(u, v))).to_vec()
    } else {
        vec![
            Segment::Line(at(0.0, -0.4)),
            Segment::Cubic(at(0.6, -0.6), at(0.6, 0.2), at(0.0, 0.5)),
            Segment::Cubic(at(-0.6, 0.2), at(-0.6, -0.6), at(0.0, -0.4)),
        ]
    };
    Arc::new(PathShape::new(vec![outline], false, square).expect("a shape"))
}

fn colored(i: usize) -> Color {
    Color::new((i * 37 % 256) as u8, (i * 91 % 256) as u8, 60, 1.0)
}

/// A mask is up to 24 pieces and turning makes a new one every frame. Their number is what the frame is allowed to
/// cost; a write to the texture for each of them is not.
#[test]
fn turning_shapes_write_a_row_of_the_mask_atlas_at_once() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP: no GPU adapter");
        return;
    };
    const SHAPES: usize = 394;
    // Rows of cells for small outlines and of tiles for the others.
    const ROWS: u64 = 30 + 64;
    let mut r = renderer(&gpu);
    draw(&gpu, &mut r, &[DisplayCommand::SolidColor(Color::BLACK, Rect::new(0.0, 0.0, 9.0, 9.0))], (0.0, 0.0));
    assert!(r.path_atlas.is_none(), "no atlas without an outline");
    for frame in 0..12 {
        let list: Vec<_> = (0..SHAPES)
            .map(|i| DisplayCommand::FillPath { shape: turning(i, frame), paint: PathPaint::Color(colored(i)) })
            .collect();
        draw(&gpu, &mut r, &list, (0.0, 0.0));
        let s = r.last_frame_stats();
        println!(
            "turning: frame {frame}: masks {} rough {} texels {} quads {} draws {} writes {} bytes {}",
            s.path_masks_rasterized, s.path_masks_rough, s.path_mask_texels, s.quads, s.draws, s.path_mask_writes, s.path_mask_bytes
        );
        assert_eq!((s.path_masks_rasterized, s.path_masks_rough, s.draws), (SHAPES as u64, 0, 1), "frame {frame}");
        assert!((1..=ROWS).contains(&s.path_mask_writes), "frame {frame}: {} writes", s.path_mask_writes);
        assert!(s.path_mask_bytes <= 2048 * 2048, "frame {frame}: {} bytes", s.path_mask_bytes);
    }
    // Nothing new, nothing written.
    let still = vec![DisplayCommand::FillPath { shape: turning(1, 0), paint: PathPaint::Color(Color::BLACK) }];
    draw(&gpu, &mut r, &still, (0.0, 0.0));
    draw(&gpu, &mut r, &still, (0.0, 0.0));
    assert_eq!(r.last_frame_stats().path_mask_writes, 0);
}

/// The atlas holds about two of these frames, so from the third on new masks take the places of old ones in the
/// middle of a frame, with some of its passes submitted already. Each frame is what a renderer that starts with it
/// and submits every pass at once draws.
#[test]
fn places_taken_over_in_the_middle_of_a_frame_draw_what_an_empty_atlas_does() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP: no GPU adapter");
        return;
    };
    const SHAPES: usize = 336;
    let mut kept = renderer(&gpu);
    for frame in 0..7 {
        let mut list = Vec::new();
        for i in 0..SHAPES {
            // Every fourth stays as it is, so its place is among those written over.
            let shape = turning(i, if i % 4 == 3 { 0 } else { frame });
            let b = shape.bounds();
            list.push(DisplayCommand::FillPath { shape, paint: PathPaint::Color(colored(i)) });
            // A box over the shape ends the batch.
            let middle = Rect::new(b.x + b.width / 2.0 - 3.0, b.y + b.height / 2.0 - 3.0, 6.0, 6.0);
            list.push(DisplayCommand::SolidColor(colored(i + 1), middle));
        }
        let pixels = draw(&gpu, &mut kept, &list, (0.0, 0.0));
        let s = kept.last_frame_stats();
        assert!(s.submits > 1 && s.batch_flushes > 256, "frame {frame}: {} submits, {} flushes", s.submits, s.batch_flushes);
        assert_eq!(s.path_masks_rough, 0, "frame {frame}");
        let mut fresh = renderer(&gpu);
        fresh.immediate_submits = true;
        assert!(pixels == draw(&gpu, &mut fresh, &list, (0.0, 0.0)), "frame {frame} differs");
    }
    let (held, _) = kept.path_masks.held();
    assert!(held < SHAPES * 3, "{held} masks held: none has given up its place");
}

/// Text, an image, a box, a gradient and a second outline, each under and over an outline, in every order of three
/// and with an outline between: the picture is the one a flush before every command gives.
#[test]
fn what_is_under_and_over_an_outline_stays_there() {
    let Some(gpu) = gpu() else {
        eprintln!("SKIP: no GPU adapter");
        return;
    };
    let (mut r, mut one_by_one) = (renderer(&gpu), renderer(&gpu));
    for r in [&mut r, &mut one_by_one] {
        r.upload_image("a.png", 16, 16, &[30u8, 120, 200, 255].repeat(16 * 16)).unwrap();
    }
    one_by_one.max_batch_bytes = 1;
    let image = |x: f32, y: f32| {
        let rect = Rect::new(x + 6.0, y + 6.0, 16.0, 16.0);
        DisplayCommand::Image {
            url: "a.png".to_string(),
            src_rect: None,
            dest_rect: rect,
            object_fit: ObjectFit::Fill,
            content_box: rect,
            object_position: (0.5, 0.5),
            object_position_offset: (0.0, 0.0),
            opacity: 1.0,
            current_color: Color::BLACK,
        }
    };
    let gradient = |x: f32, y: f32| DisplayCommand::LinearGradient {
        rect: Rect::new(x + 4.0, y + 10.0, 24.0, 8.0),
        direction: rustkit_css::GradientDirection::ToRight,
        stops: vec![rustkit_css::ColorStop::new(Color::BLACK, None), rustkit_css::ColorStop::new(Color::WHITE, None)],
        repeating: false,
        border_radius: Default::default(),
    };
    let outline = |x: f32, y: f32, d: f32, color: Color| {
        let points = [(x + d, y + d), (x + 26.0, y + 3.0), (x + 23.0, y + 25.0), (x + 2.0, y + 21.0)];
        let shape = PathShape::new(vec![points.map(Segment::Line).to_vec()], false, false).expect("a shape");
        DisplayCommand::FillPath { shape: Arc::new(shape), paint: PathPaint::Color(color) }
    };
    let thing = |kind: usize, x: f32, y: f32| match kind {
        0 => outline(x, y, 0.0, Color::new(200, 30, 30, 1.0)),
        1 => outline(x + 5.0, y + 4.0, 3.0, Color::new(30, 30, 200, 0.5)),
        2 => text("MWMW", x, y + 4.0, Color::new(0, 120, 0, 1.0)),
        3 => image(x, y),
        4 => DisplayCommand::SolidColor(Color::new(240, 200, 0, 1.0), Rect::new(x + 9.0, y + 2.0, 8.0, 22.0)),
        5 => gradient(x, y),
        _ => DisplayCommand::FillRect { rect: Rect::new(x + 2.0, y + 12.0, 20.0, 5.0), color: Color::new(0, 200, 200, 1.0) },
    };
    const KINDS: usize = 7;
    let orders: Vec<[usize; 3]> = (0..KINDS.pow(3)).map(|n| [n / 49, n / 7 % 7, n % 7]).filter(|o| o.contains(&0)).collect();
    let place = |n: usize| (10.0 + (n % 24) as f32 * 42.0, 10.0 + (n / 24) as f32 * 42.0);
    let paper = DisplayCommand::SolidColor(Color::WHITE, Rect::new(0.0, 0.0, W, H));
    // Each order in a frame of its own, so that no other flushes for it; then all of them in one.
    let one = |n: usize, order: &[usize; 3]| order.map(|kind| thing(kind, place(n).0, place(n).1));
    let mut lists: Vec<(String, Vec<DisplayCommand>)> =
        orders.iter().enumerate().map(|(n, o)| (format!("{o:?}"), one(n, o).to_vec())).collect();
    lists.push(("all, one after the other".into(), orders.iter().enumerate().flat_map(|(n, o)| one(n, o)).collect()));
    let layer = |k: usize| orders.iter().enumerate().map(move |(n, o)| thing(o[k], place(n).0, place(n).1));
    lists.push(("all, the lowest first".into(), (0..3).flat_map(layer).collect()));
    for (name, mut list) in lists {
        list.insert(0, paper.clone());
        let (batched, single) = (draw(&gpu, &mut r, &list, (0.0, 0.0)), draw(&gpu, &mut one_by_one, &list, (0.0, 0.0)));
        assert!(batched == single, "{name}: {} px differ", batched.chunks(4).zip(single.chunks(4)).filter(|(a, b)| a != b).count());
        let flushes = [&r, &one_by_one].map(|r| r.last_frame_stats().batch_flushes);
        assert!(flushes[0] < flushes[1], "{name}: {flushes:?}");
    }
}
