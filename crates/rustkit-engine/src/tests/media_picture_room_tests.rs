//! Two MediaSource videos of a page whose order needs many pictures out at once: they share the memory
//! for them ([`rustkit_media::pictures::MOST_BYTES`]), and each still shows every picture.

use super::*;
use rustkit_media::mse::SourceBuffer;
use rustkit_media::pictures::MOST_BYTES;

const UHD: usize = 3840 * 2160 * 4;
const HD: usize = 1920 * 1080 * 4;

/// The colour the fixture generator drew in the n-th frame of a second.
const COLOURS: [[u8; 3]; 10] = [
    [255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0], [0, 255, 255],
    [255, 0, 255], [255, 255, 255], [0, 0, 0], [255, 128, 0], [128, 0, 255],
];

struct Video {
    codec: Codec,
    frames: Vec<CodedFrame>,
}

impl Video {
    /// The first `count` frames of `dir` as one group that is shown from the last to the first, after
    /// its sync frame.
    fn reversed(dir: &str, count: usize) -> Video {
        let mut buffer = SourceBuffer::new();
        for name in ["init.mp4", "seg1.m4s", "seg2.m4s"] {
            let path = format!("{}/../../fixtures/media/mse/{dir}/{name}", env!("CARGO_MANIFEST_DIR"));
            buffer.append(&std::fs::read(path).expect("fixture")).expect("append");
        }
        let mut frames = buffer.frames(true)[..count].to_vec();
        for (n, frame) in frames.iter_mut().enumerate().skip(1) {
            frame.pts = (count - n) as f64 / 10.0;
            frame.sync = false;
        }
        Video { codec: buffer.codec(true).expect("a codec").clone(), frames }
    }

    fn coded(&self) -> Coded<'_> {
        Coded { configs: std::slice::from_ref(&self.codec), frames: self.frames.iter().collect(), changes: 0 }
    }

    /// The colour shown at `tenth`.
    fn colour(&self, tenth: usize) -> [u8; 3] {
        COLOURS[(self.frames.len() - tenth) % self.frames.len() % 10]
    }
}

/// Elements 0, 1, ... that play `videos`.
fn page(videos: &[Video]) -> MediaElements {
    let mut media = MediaElements::default();
    for node in 0..videos.len() {
        let mut e = MediaElement::new(true);
        e.state.ready_state = 4;
        e.stage = Stage::Mse {
            id: node as u32,
            metadata: true,
            data: true,
            changed: false,
            key: mse_video_key(node),
            shown: None,
            shown_until: 0.0,
            looked_at: None,
            handed: None,
            presented: false,
            decoder: None,
            audio: None,
            audio_failed: false,
            source_ended: false,
            clock: None,
            near: 0.0,
        };
        media.elements.insert(node, e);
    }
    media
}

/// Show each video's picture at `tenth`; each has to be the right one.
fn show(media: &mut MediaElements, videos: &[Video], tenth: usize) {
    let now = tenth as f64 / 10.0;
    media.elements.values_mut().for_each(|e| e.state.current_time = now);
    media.show_mse_frames(false, |id, _, wanted, f| {
        if wanted(now, 0) {
            f(videos[id as usize].coded());
        }
    });
    assert!(media.take_mse_decode_errors().is_empty());
    for (node, e) in &media.elements {
        let Stage::Mse { key, .. } = &e.stage else { unreachable!() };
        let picture = frame_to_upload(key.as_str(), true).unwrap_or_else(|| panic!("video {node} shows nothing at {tenth}"));
        let got = picture.pixel_rgb(picture.width / 2, picture.height / 2);
        let want = videos[*node].colour(tenth);
        assert!(got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 12), "video {node} at {tenth}: {got:?}, not {want:?}");
    }
}

fn held(media: &MediaElements) -> usize {
    let one = |e: &MediaElement| match &e.stage {
        Stage::Mse { decoder: Some(decoder), .. } => decoder.held(),
        _ => 0,
    };
    media.elements.values().map(one).sum()
}

/// A paused video's frame gave no picture (here: no decoder has its codec). What takes its place at the
/// same time is shown, although the video did not move.
#[test]
fn what_takes_the_place_of_a_frame_without_a_picture_is_shown() {
    let video = Video::reversed("b1080", 10);
    let mut media = page(std::slice::from_ref(&video));
    // Not the element of the other test: the pictures are kept by its number.
    let mut e = media.elements.remove(&0).expect("one video");
    let Stage::Mse { key, .. } = &mut e.stage else { unreachable!() };
    *key = mse_video_key(7);
    let key = key.as_str().to_string();
    media.elements.insert(7, e);
    for (codec, shows) in [(Codec::Other(*b"none"), false), (video.codec.clone(), true)] {
        media.show_mse_frames(false, |_, _, wanted, f| {
            if wanted(0.0, 0) {
                f(Coded { configs: std::slice::from_ref(&codec), ..video.coded() });
            }
        });
        assert_eq!(frame_to_upload(&key, true).is_some(), shows);
    }
}

#[test]
fn two_videos_share_the_memory_for_pictures_and_neither_starves() {
    let videos = [Video::reversed("b2160", 10), Video::reversed("b1080", 20)];
    // What each takes when it is alone.
    let alone = [0, 1].map(|node| {
        let mut media = page(&videos);
        media.elements.retain(|n, _| *n == node);
        show(&mut media, &videos, 0);
        show(&mut media, &videos, 1);
        held(&media)
    });
    let most = MOST_BYTES + 2 * (UHD + HD);
    assert!(alone[0] + alone[1] > most, "{alone:?}: together they would take too much");
    let mut media = page(&videos);
    for tenth in 0..10 {
        show(&mut media, &videos, tenth);
        assert!(held(&media) <= most, "{} bytes at {tenth}", held(&media));
    }
    // One closes: the other has the room it has alone.
    for closed in [1, 0] {
        let mut media = page(&videos);
        show(&mut media, &videos, 0);
        show(&mut media, &videos, 1);
        media.elements.remove(&closed);
        show(&mut media, &videos, 0);
        show(&mut media, &videos, 1);
        assert_eq!(held(&media), alone[1 - closed]);
    }
}

/// A thread for each video that plays, four at most; none when it is paused, hidden or gone.
#[test]
fn a_playing_video_has_a_thread_and_no_other() {
    let videos: Vec<Video> = (0..5).map(|_| Video::reversed("b1080", 10)).collect();
    let mut media = page(&videos);
    media.clock = Some(Arc::new(rustkit_media::host::SilentHost));
    // Not the elements of the other tests: the pictures are kept by their number.
    for node in 0..5 {
        let mut e = media.elements.remove(&node).expect("a video");
        let Stage::Mse { key, .. } = &mut e.stage else { unreachable!() };
        *key = mse_video_key(20 + node);
        media.elements.insert(20 + node, e);
    }
    let threads = |media: &MediaElements| {
        let mut with: Vec<usize> = media.elements.iter().filter(|(_, e)| mse_decoder(e).is_some_and(MseDecoder::has_thread)).map(|(n, _)| *n).collect();
        with.sort();
        with
    };
    let turn = |media: &mut MediaElements, hidden: bool| {
        media.show_mse_frames(hidden, |id, _, wanted, f| {
            if wanted(0.0, 0) {
                f(videos[id as usize].coded());
            }
        });
        assert!(media.take_mse_decode_errors().is_empty());
    };
    turn(&mut media, false);
    assert!(threads(&media).is_empty(), "paused");
    media.elements.values_mut().for_each(|e| e.state.paused = false);
    turn(&mut media, false);
    let four = threads(&media);
    assert_eq!(four.len(), 4);
    turn(&mut media, false);
    assert_eq!(threads(&media), four);
    media.elements.get_mut(&four[0]).expect("a video").state.paused = true;
    turn(&mut media, false);
    let now = threads(&media);
    assert!(now.len() == 4 && !now.contains(&four[0]), "the fifth has the place: {now:?}");
    media.elements.remove(&now[0]);
    turn(&mut media, false);
    assert_eq!(threads(&media), now[1..]);
    turn(&mut media, true);
    assert!(threads(&media).is_empty(), "hidden");
}
