//! The pictures `decode_shown` gives for streams with reordered frames, each named by the colour
//! the fixture generator drew (tools/media_fixtures/make_mse_fixtures.swift, COLOURS), and how
//! many frames it decodes for them.

use super::*;
use rustkit_media::decoding::Undecodable;
use rustkit_media::mse::SourceBuffer;
use rustkit_media::pictures::{Ahead, MOST_BYTES};

const COLOURS: [[u8; 3]; 10] = [
    [255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0], [0, 255, 255],
    [255, 0, 255], [255, 255, 255], [0, 0, 0], [255, 128, 0], [128, 0, 255],
];

/// The picture of `gop` shown at `now`, decoded here.
fn decode_shown(
    decoder: &mut Option<MseDecoder>,
    codec: &Codec,
    gop: &[&CodedFrame],
    now: f64,
    held: usize,
) -> Result<Option<RgbaFrame>, Undecodable> {
    let decoder = decoder.get_or_insert_with(|| MseDecoder::new(Default::default()));
    decoder.set_room(MOST_BYTES.saturating_sub(held));
    decoder.hand_over(std::slice::from_ref(codec), gop.iter().copied().cloned().collect(), now);
    Ok(decoder.show(now, true)?.map(|shown| shown.picture))
}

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
        let picture = decode_shown(&mut decoder, codec, &gop, gop[at].pts, 0).expect("decodes");
        shown(picture).and_then(|colour| drawn.iter().position(|d| *d == colour))
    });
    let pictures = pictures.collect();
    (pictures, decoder.unwrap().given())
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
            let (codec, gop, _, pts) = buffer.video_gop(n as f64 / 10.0 + 0.05).expect("a frame");
            let picture = decode_shown(&mut decoder, codec, &gop, pts, 0).expect("decodes");
            pictures.push(shown(picture));
        }
        let expected: Vec<_> = (0..20).map(|n| Some(n % 10)).collect();
        assert_eq!((dir, pictures, decoder.unwrap().given()), (dir, expected, 20));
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

/// The frames of both segments of `dir` as one GOP, the n-th decoded the `times[n]`-th shown, asked
/// for in the order `asks`. For each what it shows and what it should, and the frames decoded so far.
fn asked_in_turn(dir: &str, times: &[usize], asks: &[usize]) -> Vec<(usize, Option<usize>, Option<usize>, usize)> {
    let buffer = stream(dir);
    let codec = buffer.codec(true).expect("a codec");
    let mut frames: Vec<CodedFrame> = Vec::new();
    for t in [0.05, 1.05] {
        frames.extend(buffer.video_gop(t).expect("a GOP").1.into_iter().cloned());
    }
    frames.truncate(times.len());
    let drawn: Vec<usize> = frames.iter().map(|f| (f.pts * 10.0).round() as usize % 10).collect();
    for (n, (frame, time)) in frames.iter_mut().zip(times).enumerate() {
        frame.pts = *time as f64 / 10.0;
        frame.sync = n == 0;
    }
    let gop: Vec<&CodedFrame> = frames.iter().collect();
    let mut decoder = None;
    let mut seen = Vec::new();
    for ask in asks {
        let at = times.iter().position(|t| t == ask).unwrap();
        let picture = decode_shown(&mut decoder, codec, &gop, gop[at].pts, 0).expect("decodes");
        seen.push((*ask, shown(picture), Some(drawn[at]), decoder.as_ref().unwrap().given()));
    }
    seen
}

/// As many pictures are out as are kept, and the video jumps past them all, then back.
#[test]
fn a_jump_past_the_pictures_that_are_out_shows_the_asked_frame() {
    // Five 4K pictures, 2 to 6, are out when 1 is shown.
    let uhd = [0, 6, 5, 4, 3, 2, 1, 7, 8, 9];
    let seen = asked_in_turn("b2160", &uhd, &[0, 1, 7, 8, 9, 3, 4]);
    // Back to 3, the fifth decoded: from the sync frame again.
    let decoded = [1, 7, 8, 9, 10, 15, 15];
    for ((ask, picture, drawn, count), expected) in seen.into_iter().zip(decoded) {
        assert_eq!((ask, picture, count), (ask, drawn, expected), "4K");
    }
    // Sixteen 1080p pictures, 2 to 17.
    let mut hd: Vec<usize> = (0..20).collect();
    hd[1..18].reverse();
    let seen = asked_in_turn("b1080", &hd, &[0, 1, 18, 19, 5, 6]);
    let decoded = [1, 18, 19, 20, 34, 34];
    for ((ask, picture, drawn, count), expected) in seen.into_iter().zip(decoded) {
        assert_eq!((ask, picture, count), (ask, drawn, expected), "1080p");
    }
}

/// The frames passed over on the way to a later one are there after a seek back.
#[test]
fn a_seek_back_shows_the_asked_frame() {
    let buffer = stream("b1080");
    let (codec, gop, _, _) = buffer.video_gop(0.05).expect("a GOP");
    let mut decoder = None;
    let mut show = |t: f64| shown(decode_shown(&mut decoder, codec, &gop, t, 0).expect("decodes"));
    assert_eq!([0.0, 0.9, 0.4, 0.4, 0.5].map(&mut show), [Some(0), Some(9), Some(4), None, Some(5)]);
}

/// The same bytes appended again, and what a removal leaves: other frames, or fewer than were fed.
#[test]
fn an_append_over_the_frames_fed_and_a_removal_end_the_run() {
    let mut buffer = stream("b1080");
    let mut decoder = None;
    let mut show = |buffer: &SourceBuffer, t: f64| {
        let (codec, gop, _, pts) = buffer.video_gop(t).expect("a frame");
        shown(decode_shown(&mut decoder, codec, &gop, pts, 0).expect("decodes"))
    };
    assert_eq!(show(&buffer, 0.55), Some(5));
    let path = format!("{}/../../fixtures/media/mse/b1080/seg1.m4s", env!("CARGO_MANIFEST_DIR"));
    buffer.append(&std::fs::read(&path).expect("fixture")).expect("append");
    assert_eq!(show(&buffer, 0.65), Some(6));
    let decoded = decoder.as_ref().unwrap().given();
    assert!(decoded > 10, "{decoded} frames decoded: the run went on over the new frames");
}

/// A part of a moving pattern removed or replaced: each frame that is left is the picture that was drawn, and
/// not one decoded without the frame it refers to.
#[test]
fn what_a_removal_leaves_is_shown_whole() {
    let whole = stream("m128");
    let picture = |buffer: &SourceBuffer, n: usize| {
        let (codec, gop, _, pts) = buffer.video_gop(n as f64 / 10.0 + 0.05)?;
        assert_eq!((pts * 10.0).round() as usize, n);
        decode_shown(&mut None, codec, &gop, pts, 0).unwrap_or_else(|e| panic!("frame {n}: {e:?}"))
    };
    for from in 0..10 {
        let mut buffer = stream("m128");
        buffer.remove(from as f64 / 10.0, (from + 1) as f64 / 10.0);
        let left: Vec<usize> = (0..20).filter(|n| buffer.buffered(false).iter().any(|r| (r.0..r.1).contains(&(*n as f64 / 10.0 + 0.05)))).collect();
        assert!(left.ends_with(&(10..20).collect::<Vec<_>>()), "{from}: {left:?}");
        for n in left {
            let (got, want) = (picture(&buffer, n).expect("a picture"), picture(&whole, n).expect("a picture"));
            assert!(got.rgba == want.rgba, "without frame {from}, frame {n} is another picture");
        }
    }
}

/// Other data in the place of the group being shown, with the same times: a picture the decoder still
/// held back of the old one does not come out in the new run.
#[test]
fn a_picture_held_back_of_the_old_data_is_not_shown_in_the_new() {
    let show = |decoder: &mut Option<MseDecoder>, buffer: &SourceBuffer, n: usize| {
        let (codec, gop, _, pts) = buffer.video_gop(n as f64 / 10.0 + 0.05).expect("a frame");
        decode_shown(decoder, codec, &gop, pts, 0).expect("decodes")
    };
    let path = format!("{}/../../fixtures/media/mse/m128/seg3.m4s", env!("CARGO_MANIFEST_DIR"));
    let third = std::fs::read(path).expect("fixture");
    for until in 0..9 {
        let mut buffer = stream("m128");
        let mut decoder = None;
        let old: Vec<_> = (0..=until).map(|n| show(&mut decoder, &buffer, n).expect("a picture")).collect();
        buffer.timestamp_offset = -2.0;
        buffer.append(&third).expect("append");
        assert!(old[until].rgba != show(&mut None, &buffer, until).expect("a picture").rgba, "the data differs");
        for n in until + 1..10 {
            let want = show(&mut None, &buffer, n).expect("a picture");
            assert!(show(&mut decoder, &buffer, n).expect("a picture").rgba == want.rgba, "{n} after {until}");
        }
    }
}

/// A quality switch: the thread goes from one configuration to the other by itself, and each frame is the
/// picture that was drawn.
#[test]
fn a_thread_goes_on_over_a_change_of_configuration() {
    let mut buffer = stream("v64");
    for name in ["init.mp4", "seg2.m4s"] {
        let path = format!("{}/../../fixtures/media/mse/v128/{name}", env!("CARGO_MANIFEST_DIR"));
        buffer.append(&std::fs::read(path).expect("fixture")).expect("append");
    }
    let coded = buffer.video_from(0.0).expect("frames");
    assert_eq!((coded.configs.len(), coded.frames.len()), (2, 20));
    let mut decoder = MseDecoder::new(Default::default());
    decoder.hand_over(coded.configs, coded.frames.into_iter().cloned().collect(), 0.0);
    decoder.start(Ahead { pictures: 8, bytes: usize::MAX });
    for n in 0..20 {
        let picture = decoder.show(n as f64 / 10.0 + 0.05, true).expect("decodes").expect("a picture").picture;
        assert_eq!(picture.width, if n < 10 { 64 } else { 128 }, "{n}");
        assert_eq!(shown(Some(picture)), Some(n % 10));
    }
    assert_eq!(decoder.given(), 20);
}
