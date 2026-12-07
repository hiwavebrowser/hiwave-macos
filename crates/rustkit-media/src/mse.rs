//! MediaSource's coded-frame state machine (MEDIA-AVF Milestone 2, `docs/design/MEDIA_AVF.md`
//! §4.2): what a SourceBuffer holds after appends and removes, and the `buffered` ranges
//! script reads. Pure: no OS calls and no clock, so every rule is unit-tested against
//! Chrome 148's receipt (`docs/diagnostics/2026-12-07/media_mse_cft148.json`).
//!
//! The rules Chrome's numbers show, and this follows:
//! - A media segment (one `moof` and its `mdat`) is a coded frame group. Every track's
//!   range for the group starts at the group's earliest frame, so a track whose first
//!   frame comes a little later (H.264 behind its AAC priming) still starts at the
//!   group start.
//! - Times are `(sample time - first edit) / timescale + timestampOffset`. Frames
//!   outside the append window are dropped. An audio frame straddling its start is
//!   trimmed to it.
//! - `remove(start, end)` drops each track's frames that start in `[start, end)`, and
//!   for video the frames after them up to the next random access point.
//! - A buffer's `buffered` is the intersection of its tracks' ranges. A MediaSource's is
//!   the intersection of its buffers'. Once ended, each last range runs to the highest
//!   end time.

use crate::fmp4::{self, Codec, TrackKind};
use std::ops::Range;

/// A time range, in seconds.
pub type Span = (f64, f64);

/// One coded frame held by a SourceBuffer.
#[derive(Debug, Clone, PartialEq)]
pub struct CodedFrame {
    pub pts: f64,
    pub dts: f64,
    pub duration: f64,
    pub sync: bool,
    /// The frame's bytes.
    pub data: Vec<u8>,
}

/// What an append changed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Appended {
    /// An initialization segment was read: its `mehd` duration (None: unknown) and the
    /// video size, when it has video.
    pub init: Option<(Option<f64>, Option<(u16, u16)>)>,
    /// Coded frames added.
    pub frames: usize,
}

/// One SourceBuffer's bytes, tracks and frames.
#[derive(Debug, Default)]
pub struct SourceBuffer {
    pub timestamp_offset: f64,
    pub append_window: Range<f64>,
    pending: Vec<u8>,
    init: Option<fmp4::Init>,
    tracks: Vec<TrackBuffer>,
}

#[derive(Debug)]
struct TrackBuffer {
    video: bool,
    codec: Codec,
    ranges: Vec<Span>,
    frames: Vec<CodedFrame>,
}

impl SourceBuffer {
    pub fn new() -> Self {
        SourceBuffer {
            append_window: 0.0..f64::INFINITY,
            ..Default::default()
        }
    }

    /// Appends bytes: parses every complete box, keeps the rest for the next append.
    pub fn append(&mut self, bytes: &[u8]) -> Result<Appended, fmp4::Error> {
        let _ = bytes;
        Err(fmp4::Error::Truncated)
    }

    /// The remove algorithm over `[start, end)`.
    pub fn remove(&mut self, start: f64, end: f64) {
        let _ = (start, end);
    }

    /// `buffered`; `ended` is whether the MediaSource is ended.
    pub fn buffered(&self, ended: bool) -> Vec<Span> {
        let _ = ended;
        Vec::new()
    }

    /// The highest end time of any frame held.
    pub fn highest_end(&self) -> f64 {
        0.0
    }

    /// Whether an initialization segment has been read.
    pub fn has_init(&self) -> bool {
        self.init.is_some()
    }

    /// The frames of the first track of a kind, in presentation order.
    pub fn frames(&self, video: bool) -> &[CodedFrame] {
        self.tracks
            .iter()
            .find(|t| t.video == video)
            .map_or(&[], |t| &t.frames)
    }
}

/// A MediaSource's `buffered`: the intersection of its buffers' ranges.
pub fn buffered(buffers: &[&SourceBuffer], ended: bool) -> Vec<Span> {
    let _ = (buffers, ended);
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const RECEIPT: &str =
        include_str!("../../../docs/diagnostics/2026-12-07/media_mse_cft148.json");

    fn fixture(path: &str) -> Vec<u8> {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/media/mse/");
        std::fs::read(format!("{root}{path}")).unwrap()
    }

    /// The receipt's value at a path of keys and indices.
    fn chrome(path: &[&str]) -> Value {
        let mut v: Value = serde_json::from_str(RECEIPT).unwrap();
        v = v["cases"].clone();
        for p in path {
            v = match p.parse::<usize>() {
                Ok(i) => v[i].clone(),
                Err(_) => v[*p].clone(),
            };
        }
        v
    }

    fn spans(v: &Value) -> Vec<Span> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|r| (r[0].as_f64().unwrap(), r[1].as_f64().unwrap()))
            .collect()
    }

    /// Chrome's receipt rounds to 4 places.
    fn round(r: Vec<Span>) -> Vec<Span> {
        let f = |x: f64| (x * 1e4).round() / 1e4;
        r.into_iter().map(|(a, b)| (f(a), f(b))).collect()
    }

    fn fed(dir: &str, segs: &[u32]) -> SourceBuffer {
        let mut sb = SourceBuffer::new();
        sb.append(&fixture(&format!("{dir}/init.mp4"))).unwrap();
        for n in segs {
            sb.append(&fixture(&format!("{dir}/seg{n}.m4s"))).unwrap();
        }
        sb
    }

    #[test]
    fn init_then_segments_buffer_as_chrome() {
        let mut sb = SourceBuffer::new();
        let a = sb.append(&fixture("av/init.mp4")).unwrap();
        assert_eq!(
            a,
            Appended {
                init: Some((None, Some((64, 48)))),
                frames: 0
            }
        );
        assert_eq!(
            round(sb.buffered(false)),
            spans(&chrome(&["append", "steps", "init", "sb", "0"]))
        );
        for (n, step) in [(1, "seg1"), (2, "seg2"), (3, "seg3")] {
            sb.append(&fixture(&format!("av/seg{n}.m4s"))).unwrap();
            assert_eq!(
                round(sb.buffered(false)),
                spans(&chrome(&["append", "steps", step, "sb", "0"])),
                "{step}"
            );
        }
    }

    #[test]
    fn bytes_split_anywhere_append_the_same() {
        let whole = fed("av", &[1, 2]);
        let mut bytes = fixture("av/init.mp4");
        bytes.extend(fixture("av/seg1.m4s"));
        bytes.extend(fixture("av/seg2.m4s"));
        let mut sb = SourceBuffer::new();
        for chunk in bytes.chunks(777) {
            sb.append(chunk).unwrap();
        }
        assert_eq!(sb.buffered(false), whole.buffered(false));
        assert_eq!(sb.frames(true).len(), 20);
    }

    #[test]
    fn split_buffers_intersect_as_chrome() {
        let video = fed("v64", &[1, 2]);
        let audio = fed("a", &[1]);
        assert_eq!(
            round(video.buffered(false)),
            spans(&chrome(&["split", "steps", "a1", "sb", "0"]))
        );
        // The audio's priming edit moves it 2112/44100 s earlier; the window trims at 0.
        assert_eq!(
            round(audio.buffered(false)),
            spans(&chrome(&["split", "steps", "a1", "sb", "1"]))
        );
        assert_eq!(
            round(buffered(&[&video, &audio], false)),
            spans(&chrome(&["split", "steps", "a1", "v"]))
        );
    }

    #[test]
    fn a_skipped_segment_leaves_a_gap() {
        let sb = fed("av", &[1, 3]);
        assert_eq!(
            round(sb.buffered(false)),
            spans(&chrome(&["gap", "state", "sb", "0"]))
        );
    }

    #[test]
    fn timestamp_offset_moves_the_frames() {
        let mut sb = fed("av", &[]);
        sb.timestamp_offset = 10.0;
        sb.append(&fixture("av/seg1.m4s")).unwrap();
        assert_eq!(
            round(sb.buffered(false)),
            spans(&chrome(&["offset", "state", "sb", "0"]))
        );
        assert!((sb.frames(true)[0].pts - 10.0483).abs() < 1e-3);
    }

    #[test]
    fn remove_cuts_to_frames_and_keyframes_as_chrome() {
        let mut sb = fed("av", &[1, 2, 3]);
        sb.remove(0.5, 1.5);
        assert_eq!(
            round(sb.buffered(false)),
            spans(&chrome(&["remove", "state", "sb", "0"]))
        );
    }

    #[test]
    fn ended_runs_to_the_highest_end() {
        let mut sb = fed("av", &[1, 2, 3, 4, 5]);
        let duration = chrome(&["end", "after_end_of_stream", "ms_duration"])
            .as_f64()
            .unwrap();
        assert!(
            (sb.highest_end() - duration).abs() < 1e-4,
            "{}",
            sb.highest_end()
        );
        assert_eq!(
            round(sb.buffered(true)),
            spans(&chrome(&["end", "after_end_of_stream", "sb", "0"]))
        );
        // Reopened by an append: back to the intersection.
        sb.append(&[0, 0, 0, 0]).unwrap();
        assert_eq!(
            round(sb.buffered(false)),
            spans(&chrome(&["end", "final", "sb", "0"]))
        );
    }

    #[test]
    fn a_new_init_switches_the_size_and_keeps_the_ranges() {
        let mut sb = fed("v64", &[1, 2]);
        assert_eq!(
            round(sb.buffered(false)),
            spans(&chrome(&["switch", "steps", "small", "sb", "0"]))
        );
        let a = sb.append(&fixture("v128/init.mp4")).unwrap();
        assert_eq!(a.init, Some((None, Some((128, 96)))));
        sb.append(&fixture("v128/seg3.m4s")).unwrap();
        sb.append(&fixture("v128/seg4.m4s")).unwrap();
        assert_eq!(
            round(sb.buffered(false)),
            spans(&chrome(&["switch", "steps", "big", "sb", "0"]))
        );
        assert_eq!(sb.frames(true).len(), 40);
    }

    #[test]
    fn a_corrupt_segment_is_an_error() {
        let mut sb = fed("av", &[]);
        let mut bad = fixture("av/seg1.m4s");
        for b in &mut bad[8..64] {
            *b = 0xff;
        }
        assert!(sb.append(&bad).is_err());
        assert_eq!(chrome(&["error", "error"]).as_u64(), Some(3));
    }

    #[test]
    fn a_media_segment_before_any_init_is_an_error() {
        let mut sb = SourceBuffer::new();
        assert!(sb.append(&fixture("av/seg1.m4s")).is_err());
    }
}
