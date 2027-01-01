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
        };
        media.elements.insert(node, e);
    }
    media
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
