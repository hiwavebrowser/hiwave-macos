//! [`batch_len`] everywhere; the output's part on macOS, where the checks read the output's clock.

use super::*;

fn frame(pts: f64, duration: f64, len: usize) -> CodedFrame {
    CodedFrame { pts, dts: pts, duration, sync: true, config: 0, nr: 0, data: vec![1; len].into() }
}

fn batches(frames: &[CodedFrame], packet: f64) -> Vec<usize> {
    let all: Vec<&CodedFrame> = frames.iter().collect();
    let (mut rest, mut out) = (&all[..], Vec::new());
    while !rest.is_empty() {
        let n = batch_len(rest, packet);
        out.push(n);
        rest = &rest[n.max(1)..];
    }
    out
}

#[test]
fn a_buffer_holds_packets_that_follow_one_another() {
    let run = |step: f64, n: usize| (0..n).map(|k| frame(k as f64 * step, 0.02, 10)).collect::<Vec<_>>();
    assert_eq!(batches(&run(0.02, 20), 0.02), [8, 8, 4]);
    // 2 ms between each two: the third is 4 ms late, the fourth 6.
    assert_eq!(batches(&run(0.022, 8), 0.02), [3, 3, 2], "small gaps add up");
    assert_eq!(batches(&run(0.018, 8), 0.02), [3, 3, 2], "so do overlaps");
    let mut gap = run(0.02, 6);
    gap[4..].iter_mut().for_each(|f| f.pts += 0.5);
    assert_eq!(batches(&gap, 0.02), [4, 2]);
}

#[test]
fn a_packet_without_data_is_in_no_buffer() {
    let mut frames: Vec<_> = (0..6).map(|k| frame(k as f64 * 0.02, 0.02, 10)).collect();
    frames[2].data = Default::default();
    assert_eq!(batches(&frames, 0.02), [2, 0, 3]);
    frames.iter_mut().for_each(|f| f.data = Default::default());
    assert_eq!(batches(&frames, 0.02), [0; 6]);
    assert_eq!(batch_len(&[], 0.02), 0);
}

#[cfg(target_os = "macos")]
mod output {
    use super::*;
    use crate::audio_sync::AacOutput;
    use crate::fmp4::Codec;
    use crate::mse::SourceBuffer;
    use std::time::{Duration, Instant};

    /// Three times the fixture's 4 s.
    fn sound() -> (Vec<u8>, Vec<CodedFrame>) {
        let mut sb = SourceBuffer::new();
        let read = |name: &str| {
            std::fs::read(format!("{}/../../fixtures/media/mse/a/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
        };
        sb.append(&read("init.mp4")).unwrap();
        for k in 0..3 {
            sb.timestamp_offset = 4.0 * f64::from(k);
            (1..=4).for_each(|n| drop(sb.append(&read(&format!("seg{n}.m4s"))).unwrap()));
        }
        let Some(Codec::Aac(asc)) = sb.codec(false) else { panic!("no AAC track") };
        (asc.clone(), sb.frames(false).to_vec())
    }

    fn until(mut f: impl FnMut() -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn queued_sound_is_taken_back_while_the_output_plays_on() {
        let (asc, frames) = sound();
        let out = AacOutput::new(&asc).unwrap();
        out.set_muted(true);
        let all: Vec<&CodedFrame> = frames.iter().collect();
        let mut queued = Vec::new();
        out.enqueue_all(&all, |start, end| queued.push((start, end))).unwrap();
        assert!(queued.len() < frames.len() / 6, "{} buffers for {} packets", queued.len(), frames.len());
        assert!(queued.windows(2).all(|w| (w[1].0 - w[0].1).abs() < 0.03), "{queued:?}");
        assert!(out.set_rate_at(1.0, 0.0));
        assert!(until(|| out.rendering() && out.time() > 0.1));
        let at = queued.iter().find(|b| b.0 >= 6.0).unwrap().0;
        let (before, asked) = (out.time(), Instant::now());
        let cut = out.cut_from(at);
        assert!(asked.elapsed() < Duration::from_millis(50), "it does not wait for the answer");
        assert!(until(|| cut.answer().is_some()));
        assert_eq!(cut.answer(), Some(true));
        let tail: Vec<&CodedFrame> = all.iter().copied().filter(|f| f.pts >= at - 1e-6).collect();
        out.enqueue_all(&tail, |_, _| {}).unwrap();
        assert_eq!(out.rate(), 1.0);
        assert!(until(|| out.time() > before + 0.3));
        assert!(!out.failed());
        out.pause();
    }

    #[test]
    fn packets_without_data_are_passed() {
        let (asc, mut frames) = sound();
        frames.truncate(5);
        frames.iter_mut().for_each(|f| f.data = Default::default());
        let out = AacOutput::new(&asc).unwrap();
        let all: Vec<&CodedFrame> = frames.iter().collect();
        let mut to = 0.0;
        out.enqueue_all(&all, |start, end| {
            assert_eq!(start, end);
            to = end;
        })
        .unwrap();
        assert!((to - (frames[4].pts + frames[4].duration)).abs() < 1e-9);
    }
}
