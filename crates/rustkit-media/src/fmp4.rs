//! The fragmented-MP4 (ISO BMFF) demuxer behind MediaSource (MEDIA-AVF Milestone 2,
//! `docs/design/MEDIA_AVF.md` §4.2).
//!
//! What a SourceBuffer is fed is page input, so this parser:
//! - is safe Rust, with every read bounds-checked;
//! - never recurses on the input: each nesting level it understands (moov > trak > mdia >
//!   minf > stbl > stsd > sample entry > codec box; moof > traf > trun) is its own loop,
//!   so the depth is fixed by this code;
//! - copies nothing: coded frames name their bytes as ranges of the buffer given.
//!
//! [`split_boxes`] cuts the complete top-level boxes off an append buffer. [`parse_init`]
//! reads an initialization segment's `moov`. [`parse_fragment`] reads one `moof` with
//! the bytes after it (its `mdat`) into coded frames, with times in the track's timescale.

use std::ops::Range;

/// Why a buffer did not parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A box or field runs past the end of the bytes given.
    Truncated,
    /// A box that must be there is missing, or a field holds a value no stream has.
    Malformed(&'static str),
}

/// A complete top-level box: its four-character type and its whole extent (header
/// included) in the buffer given to [`split_boxes`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxRef {
    pub kind: [u8; 4],
    pub range: Range<usize>,
}

/// A track's codec and the configuration its decoder needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Codec {
    /// H.264: the `avcC` box's payload (AVCDecoderConfigurationRecord).
    Avc(Vec<u8>),
    /// HEVC: the `hvcC` box's payload (HEVCDecoderConfigurationRecord).
    Hevc(Vec<u8>),
    /// AAC: the AudioSpecificConfig from the `esds` box.
    Aac(Vec<u8>),
    /// A sample entry this demuxer does not decode (its four-character code).
    Other([u8; 4]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    Video { width: u16, height: u16 },
    Audio { channels: u16, sample_rate: u32 },
    Other,
}

/// One track of an initialization segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub id: u32,
    pub kind: TrackKind,
    pub codec: Codec,
    /// Units per second of this track's sample times.
    pub timescale: u32,
    /// The first edit's media time (`elst`), in `timescale` units: presentation time is
    /// a sample's time minus this. 0 without an edit list.
    pub edit_start: i64,
    /// `trex` defaults.
    pub default_duration: u32,
    pub default_size: u32,
    pub default_flags: u32,
}

/// An initialization segment.
#[derive(Debug, Clone, PartialEq)]
pub struct Init {
    pub tracks: Vec<Track>,
    /// `mehd`'s fragment duration in seconds, when the stream gives one.
    pub duration: Option<f64>,
}

/// One coded frame of a fragment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub track: u32,
    /// Decode and presentation time, in the track's timescale, before the edit list.
    pub dts: i64,
    pub pts: i64,
    pub duration: u32,
    /// A random access point.
    pub sync: bool,
    /// The frame's bytes, in the buffer given to [`parse_fragment`].
    pub data: Range<usize>,
}

/// Cuts the complete top-level boxes off the front of `buf`. Returns them and the
/// number of bytes they cover; the rest is an incomplete box waiting for more bytes.
pub fn split_boxes(buf: &[u8]) -> Result<(Vec<BoxRef>, usize), Error> {
    let _ = buf;
    Err(Error::Truncated)
}

/// Reads an initialization segment's `moov` box (`moov` is `buf[range]` as
/// [`split_boxes`] found it).
pub fn parse_init(buf: &[u8], moov: Range<usize>) -> Result<Init, Error> {
    let _ = (buf, moov);
    Err(Error::Truncated)
}

/// Reads the `moof` at `buf[moof]` into coded frames. Sample bytes are looked up in
/// `buf`, which holds the moof and the `mdat` after it.
pub fn parse_fragment(buf: &[u8], moof: Range<usize>, init: &Init) -> Result<Vec<Frame>, Error> {
    let _ = (buf, moof, init);
    Err(Error::Truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    // The fixtures of tools/media_fixtures/make_mse_fixtures.swift.
    const AV_INIT: &[u8] = include_bytes!("../../../fixtures/media/mse/av/init.mp4");
    const AV_SEG1: &[u8] = include_bytes!("../../../fixtures/media/mse/av/seg1.m4s");
    const AV_SEG2: &[u8] = include_bytes!("../../../fixtures/media/mse/av/seg2.m4s");
    const A_INIT: &[u8] = include_bytes!("../../../fixtures/media/mse/a/init.mp4");
    const A_SEG5: &[u8] = include_bytes!("../../../fixtures/media/mse/a/seg5.m4s");
    const V64_INIT: &[u8] = include_bytes!("../../../fixtures/media/mse/v64/init.mp4");
    const V64_SEG1: &[u8] = include_bytes!("../../../fixtures/media/mse/v64/seg1.m4s");
    const V128_INIT: &[u8] = include_bytes!("../../../fixtures/media/mse/v128/init.mp4");

    fn init(bytes: &[u8]) -> Init {
        let (boxes, used) = split_boxes(bytes).unwrap();
        assert_eq!(used, bytes.len());
        let moov = boxes.iter().find(|b| &b.kind == b"moov").expect("moov");
        parse_init(bytes, moov.range.clone()).unwrap()
    }

    fn frames(bytes: &[u8], init: &Init) -> Vec<Frame> {
        let (boxes, used) = split_boxes(bytes).unwrap();
        assert_eq!(used, bytes.len());
        let kinds: Vec<&[u8; 4]> = boxes.iter().map(|b| &b.kind).collect();
        assert_eq!(kinds, [b"moof", b"mdat"]);
        parse_fragment(bytes, boxes[0].range.clone(), init).unwrap()
    }

    #[test]
    fn split_keeps_an_incomplete_box_for_later() {
        let mut buf = AV_INIT.to_vec();
        buf.extend_from_slice(&AV_SEG1[..100]);
        let (boxes, used) = split_boxes(&buf).unwrap();
        let kinds: Vec<&[u8; 4]> = boxes.iter().map(|b| &b.kind).collect();
        assert_eq!(kinds, [b"ftyp", b"moov"]);
        assert_eq!(used, AV_INIT.len());
        assert_eq!(boxes[1].range, 28..AV_INIT.len());
        assert_eq!(split_boxes(&AV_INIT[..7]).unwrap(), (vec![], 0));
    }

    #[test]
    fn muxed_init_has_h264_and_aac() {
        let i = init(AV_INIT);
        assert_eq!(i.tracks.len(), 2);
        let v = &i.tracks[0];
        assert_eq!(
            (v.id, v.timescale, v.kind),
            (
                1,
                600,
                TrackKind::Video {
                    width: 64,
                    height: 48
                }
            )
        );
        match &v.codec {
            // configurationVersion 1, Baseline (66).
            Codec::Avc(c) => assert_eq!(&c[..2], &[1, 66]),
            c => panic!("video codec {c:?}"),
        }
        let a = &i.tracks[1];
        assert_eq!(
            (a.id, a.timescale, a.kind),
            (
                2,
                44100,
                TrackKind::Audio {
                    channels: 1,
                    sample_rate: 44100
                }
            )
        );
        // AAC-LC (2), 44.1 kHz (index 4), mono.
        assert_eq!(a.codec, Codec::Aac(vec![0x12, 0x08]));
        assert_eq!((v.edit_start, a.edit_start), (0, 0));
        assert_eq!(i.duration, None);
    }

    #[test]
    fn audio_init_carries_the_priming_edit() {
        let i = init(A_INIT);
        assert_eq!(i.tracks.len(), 1);
        assert_eq!(i.tracks[0].edit_start, 2112);
        assert_eq!(i.tracks[0].codec, Codec::Aac(vec![0x12, 0x08]));
    }

    #[test]
    fn renditions_have_their_sizes() {
        assert_eq!(
            init(V64_INIT).tracks[0].kind,
            TrackKind::Video {
                width: 64,
                height: 48
            }
        );
        assert_eq!(
            init(V128_INIT).tracks[0].kind,
            TrackKind::Video {
                width: 128,
                height: 96
            }
        );
    }

    #[test]
    fn muxed_fragment_has_both_tracks_frames() {
        let i = init(AV_INIT);
        let f = frames(AV_SEG2, &i);
        let video: Vec<&Frame> = f.iter().filter(|f| f.track == 1).collect();
        let audio: Vec<&Frame> = f.iter().filter(|f| f.track == 2).collect();
        assert_eq!(video.len(), 10);
        assert_eq!(audio.len(), 43);
        for (n, v) in video.iter().enumerate() {
            assert_eq!(
                (v.dts, v.pts, v.duration, v.sync),
                (629 + 60 * n as i64, 629 + 60 * n as i64, 60, true)
            );
        }
        for (n, a) in audio.iter().enumerate() {
            assert_eq!(
                (a.dts, a.duration, a.sync),
                (45056 + 1024 * n as i64, 1024, true)
            );
        }
        // Every frame's bytes are inside the mdat payload, and together they fill it.
        let mdat = 482 + 8..AV_SEG2.len();
        let mut ranges: Vec<Range<usize>> = f.iter().map(|f| f.data.clone()).collect();
        ranges.sort_by_key(|r| r.start);
        assert_eq!(ranges.first().unwrap().start, mdat.start);
        assert_eq!(ranges.last().unwrap().end, mdat.end);
        for w in ranges.windows(2) {
            assert_eq!(w[0].end, w[1].start);
        }
    }

    #[test]
    fn video_only_fragment_starts_at_zero() {
        let f = frames(V64_SEG1, &init(V64_INIT));
        assert_eq!(f.len(), 10);
        assert_eq!((f[0].pts, f[9].pts + f[9].duration as i64), (0, 600));
        // The first frame is a whole H.264 access unit: a 4-byte length, then a NAL.
        let first = &V64_SEG1[f[0].data.clone()];
        let len = u32::from_be_bytes(first[..4].try_into().unwrap()) as usize;
        assert!(len + 4 <= first.len());
    }

    #[test]
    fn tail_fragment_is_the_last_audio_frames() {
        let f = frames(A_SEG5, &init(A_INIT));
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].dts, 177152);
    }

    /// Page input can be anything: every prefix and every one-byte corruption of a real
    /// init and fragment parses or fails, and never panics or reads out of bounds.
    #[test]
    fn damaged_input_fails_without_panicking() {
        let i = init(AV_INIT);
        for bytes in [AV_INIT, AV_SEG1] {
            for end in 0..bytes.len() {
                exercise(&bytes[..end], &i);
            }
            let mut copy = bytes.to_vec();
            for at in 0..copy.len().min(700) {
                for v in [0x00, 0x7f, 0xff] {
                    let old = copy[at];
                    copy[at] = v;
                    exercise(&copy, &i);
                    copy[at] = old;
                }
            }
        }
    }

    fn exercise(bytes: &[u8], i: &Init) {
        let Ok((boxes, _)) = split_boxes(bytes) else {
            return;
        };
        for b in &boxes {
            if &b.kind == b"moov" {
                let _ = parse_init(bytes, b.range.clone());
            }
            if &b.kind == b"moof" {
                if let Ok(frames) = parse_fragment(bytes, b.range.clone(), i) {
                    for f in frames {
                        assert!(f.data.start <= f.data.end && f.data.end <= bytes.len());
                    }
                }
            }
        }
    }
}
