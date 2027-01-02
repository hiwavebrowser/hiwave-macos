use super::*;
use std::collections::VecDeque;

/// A picture that only knows its size.
#[derive(Debug, Clone, PartialEq)]
struct Sample(usize);

impl Picture for Sample {
    fn bytes(&self) -> usize {
        self.0
    }

    fn unused(self) {}
}

const HD: usize = 1920 * 1080 * 4;
const UHD: usize = 4 * HD;

/// Frames in the order they are decoded, each shown at `times[n]` tenths of a second; `sync` says which
/// stand alone. Their numbers count from `nr`.
fn frames(nr: u64, times: &[u32], sync: &[usize]) -> Vec<CodedFrame> {
    let frame = |(n, time): (usize, &u32)| CodedFrame {
        pts: f64::from(*time) / 10.0,
        dts: n as f64 / 10.0,
        duration: 0.1,
        sync: sync.contains(&n),
        config: 0,
        nr: nr + n as u64,
        data: std::sync::Arc::default(),
    };
    times.iter().enumerate().map(frame).collect()
}

/// A decoder that gives each picture `delay` frames later.
struct Decoder {
    size: usize,
    delay: usize,
    held: VecDeque<f64>,
    decoded: usize,
}

impl Decoder {
    fn new(size: usize, delay: usize) -> Decoder {
        Decoder { size, delay, held: VecDeque::new(), decoded: 0 }
    }

    /// Bring `pictures` as far as it goes at `now`. Whether anything was decoded.
    fn run(&mut self, pictures: &mut Pictures<Sample>, now: f64, ahead: Ahead) -> bool {
        let before = self.decoded;
        loop {
            match pictures.next(now, ahead) {
                Next::Decode { frames, keep_from, fresh } => {
                    assert!(!fresh || frames[0].sync, "a run starts with a frame that stands alone");
                    if fresh {
                        self.held.clear();
                    }
                    self.decoded += frames.len();
                    self.held.extend(frames.iter().map(|f| f.pts));
                    self.give(pictures, self.delay, keep_from);
                }
                Next::Finish => {
                    self.give(pictures, 0, f64::NEG_INFINITY);
                    pictures.finished();
                }
                Next::Wait => return self.decoded > before,
            }
        }
    }

    fn give(&mut self, pictures: &mut Pictures<Sample>, keep: usize, from: f64) {
        let out: Vec<f64> = self.held.drain(..self.held.len().saturating_sub(keep)).collect();
        let size = self.size;
        // Its clock counts microseconds.
        let out = out.into_iter().filter(|t| *t >= from - SAME).map(|t| ((t * 1e6).round() / 1e6, Sample(size)));
        pictures.decoded(out);
    }
}

const FEW: Ahead = Ahead { pictures: 8, bytes: 100_000_000 };

/// What is shown when asked once for each of `asks` (tenths of a second).
fn shown(pictures: &mut Pictures<Sample>, decoder: &mut Decoder, ahead: Ahead, asks: &[u32]) -> Vec<Option<u32>> {
    let one = |ask: &u32| {
        let now = f64::from(*ask) / 10.0;
        decoder.run(pictures, now, ahead);
        pictures.show(now).map(|(t, _)| (t * 10.0).round() as u32)
    };
    asks.iter().map(one).collect()
}

fn each(times: std::ops::Range<u32>) -> Vec<Option<u32>> {
    times.map(Some).collect()
}

/// Two groups with B-frames.
const REORDERED: [u32; 20] = [0, 4, 2, 1, 3, 8, 6, 5, 7, 9, 10, 14, 12, 11, 13, 18, 16, 15, 17, 19];

#[test]
fn each_picture_is_shown_once_and_decoded_once() {
    for delay in [0, 1, 4, 7] {
        for ahead in [NONE_AHEAD, FEW] {
            let mut pictures = Pictures::default();
            let mut decoder = Decoder::new(HD, delay);
            pictures.hand_over(frames(0, &REORDERED, &[0, 10]), 0.0);
            let all: Vec<u32> = (0..20).collect();
            assert_eq!(shown(&mut pictures, &mut decoder, ahead, &all), each(0..20), "{delay} {ahead:?}");
            assert_eq!(decoder.decoded, 20);
            assert_eq!(pictures.counts(), Counts { shown: 20, late: 0 });
        }
    }
}

#[test]
fn no_more_are_ready_than_allowed() {
    for (size, most) in [(HD, 8), (UHD, 3)] {
        let mut pictures = Pictures::default();
        let mut decoder = Decoder::new(size, 0);
        let times: Vec<u32> = (0..30).collect();
        pictures.hand_over(frames(0, &times, &[0]), 0.0);
        decoder.run(&mut pictures, 0.0, FEW);
        assert_eq!(pictures.ready.len(), 1 + most, "the one shown now and those ahead");
        pictures.show(0.0);
        assert!(!decoder.run(&mut pictures, 0.05, FEW), "none was used up");
        pictures.show(0.1);
        assert!(decoder.run(&mut pictures, 0.1, FEW));
        assert_eq!(pictures.ready.len(), most);
    }
}

/// Five 4K pictures come out before the one shown second: more than are kept ahead, but it has to come.
#[test]
fn what_the_order_needs_is_kept_beyond_the_limit() {
    let mut pictures = Pictures::default();
    let mut decoder = Decoder::new(UHD, 0);
    pictures.hand_over(frames(0, &[0, 6, 5, 4, 3, 2, 1, 7, 8, 9], &[0]), 0.0);
    let all: Vec<u32> = (0..10).collect();
    assert_eq!(shown(&mut pictures, &mut decoder, FEW, &all), each(0..10));
    assert_eq!(decoder.decoded, 10);
}

/// The time went on without a turn: the newest one due is shown, the others are counted.
#[test]
fn a_late_picture_is_passed_over() {
    let mut pictures = Pictures::default();
    let mut decoder = Decoder::new(HD, 0);
    let times: Vec<u32> = (0..30).collect();
    pictures.hand_over(frames(0, &times, &[0]), 0.0);
    assert_eq!(shown(&mut pictures, &mut decoder, FEW, &[0]), [Some(0)]);
    // Nothing is decoded meanwhile: what is ready is shown as far as it goes, then nothing older.
    assert_eq!(pictures.show(0.5).map(|p| p.0), Some(0.5));
    assert_eq!(pictures.show(2.0).map(|p| p.0), Some(0.8));
    assert_eq!(pictures.show(2.0), None);
    assert_eq!(pictures.counts(), Counts { shown: 3, late: 6 });
    // Then all are decoded, and only the newest is kept.
    decoder.run(&mut pictures, 2.0, NONE_AHEAD);
    assert_eq!(pictures.ready.len(), 1);
    assert_eq!(pictures.show(2.0).map(|p| p.0), Some(2.0));
    assert_eq!(pictures.counts(), Counts { shown: 4, late: 17 });
}

/// Behind by more than a group: on with the last frame that stands alone.
#[test]
fn what_is_late_is_left_out_up_to_a_frame_that_stands_alone() {
    let mut pictures = Pictures::default();
    let mut decoder = Decoder::new(HD, 2);
    let times: Vec<u32> = (0..40).collect();
    pictures.hand_over(frames(0, &times, &[0, 10, 20, 30]), 0.0);
    assert_eq!(shown(&mut pictures, &mut decoder, NONE_AHEAD, &[0]), [Some(0)]);
    let decoded = decoder.decoded;
    assert_eq!(shown(&mut pictures, &mut decoder, NONE_AHEAD, &[25]), [Some(25)]);
    // 20 to 25, and two more until the decoder gives the last one.
    assert_eq!(decoder.decoded - decoded, 8);
    assert_eq!(pictures.counts(), Counts { shown: 2, late: 24 });
}

#[test]
fn a_seek_back_starts_again_and_a_picture_never_goes_back_without_one() {
    let mut pictures = Pictures::default();
    let mut decoder = Decoder::new(HD, 0);
    let all = || frames(0, &REORDERED, &[0, 10]);
    pictures.hand_over(all(), 0.7);
    assert_eq!(shown(&mut pictures, &mut decoder, FEW, &[7]), [Some(7)]);
    assert_eq!(shown(&mut pictures, &mut decoder, FEW, &[3, 6, 7]), [None, None, None]);
    pictures.hand_over(all(), 0.3);
    assert_eq!(shown(&mut pictures, &mut decoder, FEW, &[3, 4]), [Some(3), Some(4)]);
}

/// The page brings more frames, the same ones among them: nothing is decoded twice.
#[test]
fn more_frames_go_on_where_the_decoder_is() {
    let mut pictures = Pictures::default();
    let mut decoder = Decoder::new(HD, 1);
    let all = frames(0, &REORDERED, &[0, 10]);
    pictures.hand_over(all[..7].to_vec(), 0.0);
    assert_eq!(shown(&mut pictures, &mut decoder, FEW, &[0, 1, 2]), each(0..3));
    pictures.hand_over(all.clone(), 0.2);
    let asks: Vec<u32> = (3..12).collect();
    assert_eq!(shown(&mut pictures, &mut decoder, FEW, &asks), each(3..12));
    // The page no longer has the first group.
    pictures.hand_over(all[10..].to_vec(), 1.1);
    let asks: Vec<u32> = (12..20).collect();
    assert_eq!(shown(&mut pictures, &mut decoder, FEW, &asks), each(12..20));
    assert_eq!(decoder.decoded, 20);
}

/// The page took frames away, or put others in their place: their pictures are not shown any more.
#[test]
fn a_picture_whose_frame_is_gone_is_not_shown() {
    let times: Vec<u32> = (0..20).collect();
    let all = frames(0, &times, &[0, 10]);
    let mut decoder = Decoder::new(HD, 0);
    let mut pictures = Pictures::default();
    pictures.hand_over(all.clone(), 0.5);
    assert_eq!(shown(&mut pictures, &mut decoder, FEW, &[5]), [Some(5)]);
    assert!(pictures.ready.iter().any(|p| p.0 > 0.95), "ready before they are taken away");
    pictures.hand_over(all[..10].to_vec(), 0.5);
    assert_eq!(shown(&mut pictures, &mut decoder, FEW, &[9, 15]), [Some(9), None]);
    // Others in the place of the second half of the group.
    let mut pictures = Pictures::default();
    pictures.hand_over(all.clone(), 0.2);
    assert_eq!(shown(&mut pictures, &mut decoder, FEW, &[2]), [Some(2)]);
    let mut others = all[..10].to_vec();
    others.splice(5.., frames(100, &times, &[0])[5..10].to_vec());
    let decoded = decoder.decoded;
    pictures.hand_over(others, 0.3);
    assert_eq!(shown(&mut pictures, &mut decoder, FEW, &[3, 4, 5]), each(3..6));
    assert_eq!(decoder.decoded - decoded, 10, "the group again, with the others in it");
}

/// Other data for a frame the last one fed refers to, which itself stays: its picture would be wrong.
#[test]
fn a_frame_replaced_among_those_fed_starts_the_run_again() {
    let mut pictures = Pictures::default();
    let mut decoder = Decoder::new(HD, 0);
    let mut all = frames(0, &[0, 4, 2, 1, 3], &[0]);
    pictures.hand_over(all.clone(), 0.2);
    assert_eq!(shown(&mut pictures, &mut decoder, NONE_AHEAD, &[2]), [Some(2)]);
    assert_eq!(decoder.decoded, 3);
    all[1].nr = 100;
    pictures.hand_over(all, 0.4);
    assert_eq!(shown(&mut pictures, &mut decoder, NONE_AHEAD, &[4]), [Some(4)]);
    assert_eq!(decoder.decoded, 3 + 2, "the first two again");
}

/// A frame that gives no picture does not hold up those after it.
#[test]
fn a_frame_without_a_picture_is_not_waited_for_for_ever() {
    let times: Vec<u32> = (0..30).collect();
    let mut pictures: Pictures<Sample> = Pictures::default();
    pictures.hand_over(frames(0, &times, &[0]), 0.0);
    let mut decoded = 0;
    while let Next::Decode { frames, .. } = pictures.next(0.0, NONE_AHEAD) {
        decoded += frames.len();
        pictures.decoded(frames.iter().filter(|f| f.pts > 0.0).map(|f| (f.pts, Sample(HD))));
    }
    assert_eq!(decoded, 1 + HELD_BACK as usize);
    assert_eq!(pictures.show(0.0), None);
    assert_eq!(pictures.show(0.1).map(|p| p.0), Some(0.1));
}

/// The decoder gives nothing for frame 5. Asked again, nothing is decoded; a frame in its place is shown.
#[test]
fn what_takes_the_place_of_a_frame_without_a_picture_is_shown() {
    let times: Vec<u32> = (0..30).collect();
    let mut all = frames(0, &times, &[0]);
    let mut pictures: Pictures<Sample> = Pictures::default();
    let ask = |pictures: &mut Pictures<Sample>| {
        let mut decoded = 0;
        loop {
            match pictures.next(0.5, NONE_AHEAD) {
                Next::Decode { frames, .. } => {
                    decoded += frames.len();
                    pictures.decoded(frames.iter().filter(|f| f.nr != 5).map(|f| (f.pts, Sample(HD))));
                }
                Next::Finish => pictures.finished(),
                Next::Wait => return (decoded, pictures.show(0.5).map(|p| p.0)),
            }
        }
    };
    pictures.hand_over(all.clone(), 0.5);
    assert_eq!(ask(&mut pictures).1, None);
    pictures.hand_over(all.clone(), 0.5);
    assert_eq!(ask(&mut pictures), (0, None));
    all[5].nr = 99;
    pictures.hand_over(all, 0.5);
    assert_eq!(ask(&mut pictures).1, Some(0.5));
}

/// An append brings a frame that is shown before one already shown: it is counted, not waited for.
#[test]
fn a_frame_appended_too_late_is_counted() {
    let mut pictures = Pictures::default();
    let mut decoder = Decoder::new(HD, 0);
    let all = frames(0, &[0, 1, 2, 4, 5, 3, 6, 7], &[0]);
    pictures.hand_over(all[..5].to_vec(), 0.0);
    assert_eq!(shown(&mut pictures, &mut decoder, FEW, &[0, 1, 2, 4]), [Some(0), Some(1), Some(2), Some(4)]);
    pictures.hand_over(all, 0.4);
    assert_eq!(shown(&mut pictures, &mut decoder, FEW, &[4, 5, 6, 7]), [None, Some(5), Some(6), Some(7)]);
    assert_eq!(pictures.counts(), Counts { shown: 7, late: 1 });
    // Nor when it never gives a picture.
    let mut pictures: Pictures<Sample> = Pictures::default();
    let all = frames(0, &[0, 2, 1, 3, 4, 5], &[0]);
    pictures.hand_over(all[..2].to_vec(), 0.2);
    decoder.run(&mut pictures, 0.2, NONE_AHEAD);
    assert_eq!(pictures.show(0.2).map(|p| p.0), Some(0.2));
    pictures.hand_over(all, 0.2);
    assert_eq!(pictures.next(0.2, NONE_AHEAD), Next::Wait);
}

/// A stream whose order needs more than there is room for: some are decoded again, none is shown wrongly.
#[test]
fn without_room_a_picture_is_decoded_again() {
    let mut pictures = Pictures::default();
    pictures.set_room(0);
    let mut decoder = Decoder::new(UHD, 0);
    let all = frames(0, &[0, 6, 5, 4, 3, 2, 1, 7, 8, 9], &[0]);
    for time in 0..10 {
        let now = f64::from(time) / 10.0;
        pictures.hand_over(all.clone(), now);
        assert_eq!(shown(&mut pictures, &mut decoder, NONE_AHEAD, &[time]), [Some(time)]);
        assert!(pictures.held() <= 4 * UHD, "{} bytes", pictures.held());
    }
    assert!(decoder.decoded > 10);
}

/// Pictures passed over take no room from the one that is due, here at 30 pictures a second, whose times the
/// decoder rounds up.
#[test]
fn without_room_the_picture_due_is_kept_and_not_one_passed_over() {
    let all = || {
        let mut all = frames(0, &[0, 16, 8, 4, 2, 1, 3, 6, 5, 7, 12, 10, 9, 11, 14, 13, 15], &[0]);
        all.iter_mut().for_each(|f| f.pts /= 3.0);
        all
    };
    let mut pictures = Pictures::default();
    pictures.set_room(0);
    let mut decoder = Decoder::new(UHD, 0);
    for frame in [1, 14, 14] {
        let now = all().iter().find(|f| (f.pts * 30.0).round() as u32 == frame).unwrap().pts;
        pictures.hand_over(all(), now);
        decoder.run(&mut pictures, now, NONE_AHEAD);
        if let Some((t, _)) = pictures.show(now) {
            assert_eq!((t * 30.0).round() as u32, frame);
        }
        assert!(pictures.shown.is_some_and(|t| (t - now).abs() < SAME), "{frame}: {:?} is shown", pictures.shown);
    }
}

/// A long group of pyramids of eight B-frames, whose video has no room left by others: each frame is asked for in
/// turn and decoded once.
#[test]
fn without_room_a_pyramid_of_eight_is_decoded_once() {
    let times: Vec<u32> = [0].into_iter().chain((0..18).flat_map(|n| [8, 4, 2, 1, 3, 6, 5, 7].map(|t| 8 * n + t))).collect();
    for delay in 0..4 {
        let mut pictures = Pictures::default();
        pictures.set_room(0);
        let mut decoder = Decoder::new(HD, delay);
        for time in 0..times.len() as u32 {
            pictures.hand_over(frames(0, &times, &[0]), f64::from(time) / 10.0);
            assert_eq!(shown(&mut pictures, &mut decoder, NONE_AHEAD, &[time]), [Some(time)]);
        }
        assert!(decoder.decoded <= times.len(), "{} frames decoded for {}, {delay} held back", decoder.decoded, times.len());
    }
}

/// Frame 9 gives no picture, and the time goes back from there: those before it were not brought out.
#[test]
fn a_seek_back_from_a_frame_without_a_picture_starts_again() {
    let all = || frames(0, &(0..20).collect::<Vec<_>>(), &[0]);
    let mut pictures: Pictures<Sample> = Pictures::default();
    let mut ask = |time: u32| {
        let now = f64::from(time) / 10.0;
        pictures.hand_over(all(), now);
        loop {
            match pictures.next(now, NONE_AHEAD) {
                Next::Decode { frames, keep_from, .. } => {
                    let out = frames.iter().filter(|f| f.nr != 9 && f.pts >= keep_from - SAME);
                    pictures.decoded(out.map(|f| (f.pts, Sample(HD))));
                }
                Next::Finish => pictures.finished(),
                Next::Wait => return pictures.show(now).map(|(t, _)| (t * 10.0).round() as u32),
            }
        }
    };
    assert_eq!([1, 9, 4, 5].map(&mut ask), [Some(1), None, Some(4), Some(5)]);
}
