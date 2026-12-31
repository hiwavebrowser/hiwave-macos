//! The pictures `decode_shown` gives for streams with reordered frames, each named by the colour
//! the fixture generator drew (tools/media_fixtures/make_mse_fixtures.swift, COLOURS), and how
//! many frames it decodes for them.

use super::*;
use rustkit_media::mse::SourceBuffer;

const COLOURS: [[u8; 3]; 10] = [
    [255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0], [0, 255, 255],
    [255, 0, 255], [255, 255, 255], [0, 0, 0], [255, 128, 0], [128, 0, 255],
];

fn stream(dir: &str) -> SourceBuffer {
    let mut buffer = SourceBuffer::new();
    for name in ["init.mp4", "seg1.m4s", "seg2.m4s"] {
        let path = format!("{}/../../fixtures/media/mse/{dir}/{name}", env!("CARGO_MANIFEST_DIR"));
        buffer.append(&std::fs::read(path).expect("fixture")).expect("append");
    }
    buffer
}

/// The number of the frame a picture shows (0 to 9); `None` for no picture.
fn shown(picture: Option<RgbaFrame>) -> Option<usize> {
    let picture = picture?;
    let got = picture.pixel_rgb(picture.width / 2, picture.height / 2);
    let far = |want: &[u8; 3]| got.iter().zip(want).map(|(g, w)| g.abs_diff(*w)).max();
    COLOURS.iter().position(|want| far(want) <= Some(12))
}

/// Show the first GOP of `dir`, its frames retimed so that the n-th decoded is the `times[n]`-th
/// shown. Which decoded frame each time shows, and how many frames were decoded.
fn played(dir: &str, times: [usize; 10]) -> (Vec<Option<usize>>, usize) {
    let buffer = stream(dir);
    let (codec, gop, _, _) = buffer.video_gop(0.05).expect("a GOP");
    let drawn: Vec<usize> = gop.iter().map(|f| (f.pts * 10.0).round() as usize).collect();
    let mut frames: Vec<CodedFrame> = gop.into_iter().cloned().collect();
    assert_eq!(frames.len(), 10);
    for (frame, time) in frames.iter_mut().zip(times) {
        frame.pts = time as f64 / 10.0;
    }
    let gop: Vec<&CodedFrame> = frames.iter().collect();
    let mut decoder = None;
    let pictures = (0..10).map(|time| {
        let at = times.iter().position(|t| *t == time).unwrap();
        let picture = decode_shown(&mut decoder, codec, &gop, at, gop[at].pts).expect("decodes");
        shown(picture).and_then(|colour| drawn.iter().position(|d| *d == colour))
    });
    let pictures = pictures.collect();
    (pictures, decoder.unwrap().decoded)
}

/// The decode index of each time.
fn asked(times: [usize; 10]) -> Vec<Option<usize>> {
    (0..10).map(|time| times.iter().position(|t| *t == time)).collect()
}

#[test]
fn a_stream_with_b_frames_shows_each_frame_at_its_time() {
    for dir in ["b1080", "b2160"] {
        let buffer = stream(dir);
        let mut decoder = None;
        let mut pictures = Vec::new();
        for n in 0..20 {
            let (codec, gop, at, pts) = buffer.video_gop(n as f64 / 10.0 + 0.05).expect("a frame");
            let picture = decode_shown(&mut decoder, codec, &gop, at, pts).expect("decodes");
            pictures.push(shown(picture));
        }
        let expected: Vec<_> = (0..20).map(|n| Some(n % 10)).collect();
        assert_eq!((dir, pictures, decoder.unwrap().decoded), (dir, expected, 20));
    }
}

/// Five pictures are out before the one shown second: a pyramid of B-frames.
#[test]
fn a_deeply_reordered_stream_is_decoded_once() {
    let times = [0, 9, 8, 6, 4, 2, 1, 3, 5, 7];
    for dir in ["b1080", "b2160"] {
        assert_eq!((dir, played(dir, times)), (dir, (asked(times), 10)));
    }
}

/// Eight 4K pictures are out before the one shown second, more than are kept: those let go are
/// decoded again, not replaced by another picture.
#[test]
fn a_picture_let_go_is_decoded_again() {
    let times = [0, 9, 8, 7, 6, 5, 4, 3, 2, 1];
    let (pictures, decoded) = played("b2160", times);
    assert_eq!(pictures, asked(times));
    assert!((11..=20).contains(&decoded), "{decoded} frames decoded for 10 shown");
}
