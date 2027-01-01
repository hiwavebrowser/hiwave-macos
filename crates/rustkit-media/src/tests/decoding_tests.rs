use super::*;
use std::sync::mpsc::{channel, Receiver, Sender};

/// A picture that only knows which frame it is of.
#[derive(Debug, Clone, PartialEq)]
struct Sample(u64);

impl Picture for Sample {
    fn bytes(&self) -> usize {
        1
    }

    fn unused(self) {}
}

/// What a decoder does with a frame.
#[derive(Clone, Copy, PartialEq)]
enum Does {
    Decodes,
    Fails,
    Panics,
}

/// A decoder that, with a gate, tells each frame it is at and waits to be let on.
struct Fake {
    gate: Option<(Sender<u64>, Receiver<()>)>,
    does: fn(u64) -> Does,
}

impl Decoder for Fake {
    type Picture = Sample;

    fn decode(&mut self, _: &Codec, frames: &[CodedFrame], keep_from: f64, _: bool) -> Decoded<Sample> {
        for frame in frames {
            if let Some((at, on)) = &self.gate {
                let _ = at.send(frame.nr);
                let _ = on.recv();
            }
            match (self.does)(frame.nr) {
                Does::Decodes => {}
                Does::Fails => return Err(Undecodable),
                Does::Panics => panic!("frame {}", frame.nr),
            }
        }
        Ok(frames.iter().filter(|f| f.pts >= keep_from).map(|f| (f.pts, Sample(f.nr))).collect())
    }

    fn finish(&mut self, _: f64) -> Decoded<Sample> {
        Ok(Vec::new())
    }
}

/// Frames of a tenth of a second from 0 on, numbered from `nr`; the first stands alone.
fn frames(nr: u64, count: u64) -> Vec<CodedFrame> {
    let frame = |n: u64| CodedFrame {
        pts: n as f64 / 10.0,
        dts: n as f64 / 10.0,
        duration: 0.1,
        sync: n == 0,
        config: 0,
        nr: nr + n,
        data: Arc::default(),
    };
    (0..count).map(frame).collect()
}

const FEW: Ahead = Ahead { pictures: 8, bytes: 1000 };

fn video(fake: Fake, frames: Vec<CodedFrame>) -> Decoding<Fake> {
    let video = Decoding::new(fake);
    video.hand_over(&[Codec::Other(*b"fake")], frames, 0.0);
    video
}

fn free(does: fn(u64) -> Does) -> Fake {
    Fake { gate: None, does }
}

/// A decoder with a gate, what it is at, and what lets it on.
fn gated(does: fn(u64) -> Does) -> (Fake, Receiver<u64>, Sender<()>) {
    let (at, is_at) = channel();
    let (on, go) = channel();
    (Fake { gate: Some((at, go)), does }, is_at, on)
}

fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(30), "{what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn nr(shown: Result<Option<Shown<Sample>>, Undecodable>) -> Option<u64> {
    shown.expect("decodes").map(|s| s.picture.0)
}

#[test]
fn a_thread_keeps_pictures_ready_while_nobody_asks() {
    let mut video = video(free(|_| Does::Decodes), frames(0, 100));
    video.start(FEW);
    // The one due and eight ahead, and no more.
    until("nine pictures", || video.held() == 9);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!((video.held(), video.given()), (9, 9));
    // A turn that comes late shows the right one at once, and the thread goes on.
    assert_eq!(nr(video.show(0.55, false)), Some(5));
    until("more pictures", || video.held() == 8);
    assert_eq!(video.given(), 14);
    assert_eq!(video.counts(), Counts { shown: 1, late: 5 });
}

#[test]
fn without_a_thread_the_one_who_asks_decodes() {
    let video = video(free(|_| Does::Decodes), frames(0, 100));
    for n in 0..20 {
        assert_eq!(nr(video.show(n as f64 / 10.0, true)), Some(n));
        assert_eq!(video.given(), n + 1);
    }
}

/// While the decoder is at a frame, asking gives what is ready. Were it to wait, it would do so for ever.
#[test]
fn asking_for_what_is_ready_does_not_wait_for_the_decoder() {
    let (fake, is_at, on) = gated(|_| Does::Decodes);
    let mut video = video(fake, frames(0, 100));
    video.start(FEW);
    assert_eq!(is_at.recv(), Ok(0));
    assert_eq!(nr(video.show(0.0, false)), None);
    on.send(()).unwrap();
    assert_eq!(is_at.recv(), Ok(1));
    assert_eq!(nr(video.show(0.1, false)), Some(0), "frame 1 is being decoded");
    assert_eq!(nr(video.show(0.15, false)), None);
    drop(on);
}

/// One who has to have the picture (the first one, or after a seek) waits for the thread.
#[test]
fn the_right_picture_is_waited_for() {
    let (fake, is_at, on) = gated(|_| Does::Decodes);
    let mut video = video(fake, frames(0, 100));
    video.start(FEW);
    assert_eq!(is_at.recv(), Ok(0));
    let later = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        drop(on);
    });
    assert_eq!(nr(video.show(0.2, true)), Some(2));
    later.join().unwrap();
}

/// Other frames come while one of the old is being decoded: no picture of the old is shown after that.
#[test]
fn a_picture_of_the_old_data_is_not_shown_in_the_new() {
    let (fake, is_at, on) = gated(|_| Does::Decodes);
    let mut video = video(fake, frames(0, 10));
    video.start(FEW);
    for n in 0..4 {
        assert_eq!(is_at.recv(), Ok(n));
        if n < 3 {
            on.send(()).unwrap();
        }
    }
    assert_eq!(nr(video.show(0.0, false)), Some(0));
    video.hand_over(&[Codec::Other(*b"fake")], frames(1000, 10), 0.1);
    assert_eq!(nr(video.show(0.1, false)), None);
    drop(on);
    for n in 1..10 {
        assert_eq!(nr(video.show(n as f64 / 10.0, true)), Some(1000 + n));
    }
}

#[test]
fn a_thread_ends_when_it_is_told_and_another_goes_on_where_it_was() {
    let mut video = video(free(|_| Does::Decodes), frames(0, 100));
    for round in 0..3 {
        video.start(FEW);
        assert!(video.has_thread());
        until("pictures ahead", || video.held() >= 8);
        video.stop();
        assert!(!video.has_thread());
        until("the end of the thread", || Arc::strong_count(&video.shared) == 1);
        assert_eq!(nr(video.show(f64::from(round) / 10.0, true)), Some(round as u64));
    }
    // Nine in the first round, and one more when the second of them was shown.
    assert_eq!(video.given(), 10);
}

/// The video goes in the middle of a frame (its tab is closed): nobody waits, and the thread ends after it.
#[test]
fn a_thread_ends_with_its_video() {
    let (fake, is_at, on) = gated(|_| Does::Decodes);
    let mut video = video(fake, frames(0, 100));
    video.start(FEW);
    assert_eq!(is_at.recv(), Ok(0));
    let shared = Arc::downgrade(&video.shared);
    drop(video);
    assert_eq!(shared.strong_count(), 1, "the thread");
    drop(on);
    until("the end of the thread", || shared.strong_count() == 0);
}

#[test]
fn a_frame_that_fails_or_panics_ends_the_video_with_an_error() {
    for does in [(|n| if n == 2 { Does::Fails } else { Does::Decodes }) as fn(u64) -> Does, |n| if n == 2 { Does::Panics } else { Does::Decodes }] {
        // On the thread, and in the turn that asks.
        let mut on_thread = video(free(does), frames(0, 10));
        on_thread.start(FEW);
        until("the error", || on_thread.show(0.0, false).is_err());
        until("the end of the thread", || Arc::strong_count(&on_thread.shared) == 1);
        let here = video(free(does), frames(0, 10));
        assert_eq!(nr(here.show(0.0, true)), Some(0));
        assert_eq!(here.show(0.2, true), Err(Undecodable));
    }
}

/// A decoder that never comes back: an error, whether the page waits for the picture or not.
#[test]
fn a_decoder_that_hangs_ends_the_video_with_an_error() {
    for wait in [false, true] {
        let (fake, is_at, on) = gated(|_| Does::Decodes);
        let mut video = video(fake, frames(0, 10));
        video.shared.lock().hangs = Duration::from_millis(100);
        video.start(FEW);
        assert_eq!(is_at.recv(), Ok(0));
        until("the error", || video.show(0.0, wait).is_err());
        let shared = Arc::downgrade(&video.shared);
        drop(video);
        drop(on);
        until("the end of the thread", || shared.strong_count() == 0);
    }
}
