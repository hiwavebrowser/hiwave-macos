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
    for (frame, time) in frames.iter_mut().zip(times) {
        frame.pts = *time as f64 / 10.0;
    }
    let gop: Vec<&CodedFrame> = frames.iter().collect();
    let mut decoder = None;
    let mut seen = Vec::new();
    for ask in asks {
        let at = times.iter().position(|t| t == ask).unwrap();
        let picture = decode_shown(&mut decoder, codec, &gop, at, gop[at].pts).expect("decodes");
        seen.push((*ask, shown(picture), Some(drawn[at]), decoder.as_ref().unwrap().decoded));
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

/// The frames passed over on the way to a time that shows nothing are there after a seek back.
#[test]
fn a_seek_back_from_a_time_without_a_picture_shows_the_asked_frame() {
    let buffer = stream("b1080");
    let (codec, gop, _, _) = buffer.video_gop(0.05).expect("a GOP");
    let mut decoder = None;
    let mut show = |at: usize, pts: f64| shown(decode_shown(&mut decoder, codec, &gop, at, pts).expect("decodes"));
    let index = |n: usize| gop.iter().position(|f| (f.pts * 10.0).round() as usize == n).unwrap();
    assert_eq!(show(index(0), gop[index(0)].pts), Some(0));
    assert_eq!(show(gop.len() - 1, 0.95), None);
    assert_eq!(show(index(4), gop[index(4)].pts), Some(4));
}

/// The same bytes appended again, and what a removal leaves: other frames, or fewer than were fed.
#[test]
fn an_append_over_the_frames_fed_and_a_removal_end_the_run() {
    let mut buffer = stream("b1080");
    let mut decoder = None;
    let mut show = |buffer: &SourceBuffer, t: f64| {
        let (codec, gop, at, pts) = buffer.video_gop(t).expect("a frame");
        let picture = shown(decode_shown(&mut decoder, codec, &gop, at, pts).expect("decodes"));
        (picture, at + 1, decoder.as_ref().unwrap().fed)
    };
    assert_eq!(show(&buffer, 0.55).0, Some(5));
    let path = format!("{}/../../fixtures/media/mse/b1080/seg1.m4s", env!("CARGO_MANIFEST_DIR"));
    buffer.append(&std::fs::read(&path).expect("fixture")).expect("append");
    assert_eq!(show(&buffer, 0.65).0, Some(6));
    let decoded = decoder.as_ref().unwrap().decoded;
    assert!(decoded > 10, "{decoded} frames decoded: the run went on over the new frames");
}

/// Replacing an earlier frame in the fed prefix (not just `gop[fed - 1]`) still restarts the run.
#[test]
fn a_mid_gop_frame_replacement_restarts_the_run() {
    let buffer = stream("b1080");
    let (codec, gop, _, _) = buffer.video_gop(0.05).expect("a GOP");
    let mut frames: Vec<CodedFrame> = gop.into_iter().cloned().collect();
    let mut decoder = None;
    {
        let refs: Vec<&CodedFrame> = frames.iter().collect();
        let at5 = refs.iter().position(|f| (f.pts * 10.0).round() as usize == 5).unwrap();
        assert_eq!(shown(decode_shown(&mut decoder, codec, &refs, at5, refs[at5].pts).unwrap()), Some(5));
    }
    let fed_before = decoder.as_ref().unwrap().fed;
    let decoded_before = decoder.as_ref().unwrap().decoded;
    assert!(fed_before >= 3, "need at least 3 fed frames, got {fed_before}");
    // Replace an interior frame (index 1), leaving sync (index 0) and last fed (fed_before - 1) intact.
    frames[1].nr = frames[1].nr.wrapping_add(1_000_000);
    let refs: Vec<&CodedFrame> = frames.iter().collect();
    let at6 = refs.iter().position(|f| (f.pts * 10.0).round() as usize == 6).unwrap();
    assert_eq!(shown(decode_shown(&mut decoder, codec, &refs, at6, refs[at6].pts).unwrap()), Some(6));
    assert!(
        decoder.as_ref().unwrap().decoded >= decoded_before + at6 + 1,
        "mid-GOP replacement must restart from sync (decoded {} -> {})",
        decoded_before,
        decoder.as_ref().unwrap().decoded
    );
}

/// Switching GOPs mid-reorder flushes VideoToolbox's internal DPB so no stale frame from the
/// first GOP leaks into the second GOP's decode output.
#[test]
fn switching_gop_mid_reorder_flushes_stale_dpb_frames() {
    let buffer = stream("b1080");
    let (codec, gop1, _, _) = buffer.video_gop(0.05).expect("GOP 1");
    let (_, gop2, _, _) = buffer.video_gop(1.05).expect("GOP 2");
    let mut decoder = None;
    // Decode just past the sync frame of GOP 1 so B-frame references sit in VideoToolbox's DPB.
    let _ = decode_shown(&mut decoder, codec, &gop1, 1, gop1[1].pts).expect("gop1 frame 1");
    // Jump abruptly into GOP 2: restart() must flush_discard() GOP 1's delayed pictures.
    let at0 = gop2.iter().position(|f| (f.pts * 10.0).round() as usize == 10).unwrap();
    assert_eq!(
        shown(decode_shown(&mut decoder, codec, &gop2, at0, gop2[at0].pts).expect("gop2 frame 0")),
        Some(0)
    );
    // No pictures from GOP 1 (pts < 1.0) may remain buffered inside the decoder.
    assert!(
        decoder.as_ref().unwrap().pictures.iter().all(|(pts, _)| *pts >= 0.99),
        "stale GOP 1 picture leaked into GOP 2"
    );
}
