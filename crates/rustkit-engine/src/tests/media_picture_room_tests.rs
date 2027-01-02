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
            presented: false,
            decoder: None,
            audio: None,
            audio_failed: false,
            source_ended: false,
            clock: None,
            near: 0.0,
            told: None,
        };
        media.elements.insert(node, e);
    }
    media
}

/// Make element 0 element `node`, for a test beside others: the pictures are kept by its number. Their key.
fn give_key(media: &mut MediaElements, node: usize) -> String {
    let mut e = media.elements.remove(&0).expect("one video");
    let Stage::Mse { key, .. } = &mut e.stage else { unreachable!() };
    *key = mse_video_key(node);
    let key = key.as_str().to_string();
    media.elements.insert(node, e);
    key
}

/// Show each video's picture at `tenth`; each has to be the right one.
fn show(media: &mut MediaElements, videos: &[Video], tenth: usize) {
    let now = tenth as f64 / 10.0;
    media.elements.values_mut().for_each(|e| e.state.current_time = now);
    media.show_mse_frames(|id, _, _, f| {
        let video = &videos[id as usize];
        let gop: Vec<&CodedFrame> = video.frames.iter().collect();
        f(&video.codec, &gop, 0, now);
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
    let gop: Vec<&CodedFrame> = video.frames.iter().collect();
    let mut media = page(std::slice::from_ref(&video));
    let key = give_key(&mut media, 7);
    for (codec, shows) in [(Codec::Other(*b"none"), false), (video.codec.clone(), true)] {
        media.show_mse_frames(|_, _, skip, f| {
            if skip != Some(0.0) {
                f(&codec, &gop, 0, 0.0);
            }
        });
        assert_eq!(frame_to_upload(&key, true).is_some(), shows);
    }
}

/// The data ran out and the video was paused there, at the end of its last frame. When there is more, the
/// frame that starts at that position is shown, although the video did not move.
#[test]
fn the_frame_after_the_end_of_the_data_is_shown_when_it_comes() {
    let video = Video::reversed("b1080", 10);
    let gop: Vec<&CodedFrame> = video.frames.iter().collect();
    let mut media = page(std::slice::from_ref(&video));
    let key = give_key(&mut media, 8);
    // The position, the frame there if there is one, and whether another picture is shown.
    for (now, pts, shows) in [(0.15, Some(0.1), true), (0.2, None, false), (0.2, None, false), (0.2, Some(0.2), true), (0.2, Some(0.2), false)] {
        media.elements.values_mut().for_each(|e| e.state.current_time = now);
        media.show_mse_frames(|_, _, skip, f| {
            if let Some(pts) = pts.filter(|_| skip != pts) {
                let at = gop.iter().position(|f| f.pts == pts).expect("a frame");
                f(&video.codec, &gop, at, pts);
            }
        });
        assert_eq!(frame_to_upload(&key, true).is_some(), shows, "{now} {pts:?}");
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
    let most = MOST_BYTES + 4 * (UHD + HD);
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
