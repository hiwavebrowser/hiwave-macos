//! Queueing a MediaSource's AAC in the output by several packets a buffer, and taking back what is queued
//! from some time on while the rest plays on.

use crate::mse::CodedFrame;

/// So many packets go in one buffer: about 0.19 s, which is also how finely a cut can be placed.
pub const PACKETS: usize = 8;

/// A packet may be so far from where the packets before it in its buffer put it. Counted from the buffer's
/// start, so small steps do not add up.
const SLACK: f64 = 0.005;

/// How many of `frames` (in presentation order) go in one buffer: a buffer has one time, its start, and each
/// packet plays `packet` seconds. 0 if the first has no data.
pub fn batch_len(frames: &[&CodedFrame], packet: f64) -> usize {
    let Some(start) = frames.first().map(|f| f.pts) else { return 0 };
    let follows = |n: usize, f: &CodedFrame| !f.data.is_empty() && (f.pts - start - n as f64 * packet).abs() <= SLACK;
    frames.iter().take(PACKETS).enumerate().take_while(|(n, f)| follows(*n, f)).count()
}

#[cfg(target_os = "macos")]
pub use output::Cut;

#[cfg(target_os = "macos")]
mod output {
    use super::batch_len;
    use crate::audio_sync::AacOutput;
    use crate::mse::CodedFrame;
    use crate::vt::{block_buffer, cm_time, VtError};
    use objc2_av_foundation::AVQueuedSampleBufferRendering as _;
    use objc2_core_audio_types::AudioStreamPacketDescription;
    use objc2_core_foundation::CFRetained;
    use objc2_core_media::{CMAudioSampleBufferCreateReadyWithPacketDescriptions, CMSampleBuffer};
    use std::ptr::{self, NonNull};
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::sync::Arc;

    const WAITS: u8 = 0;
    const DONE: u8 = 1;
    const REFUSED: u8 = 2;

    /// The answer to [`AacOutput::cut_from`], which comes later and on another thread.
    pub struct Cut(Arc<AtomicU8>);

    impl Cut {
        /// Whether what was queued from there on went. `None`: no answer yet. Until it is there, sound
        /// queued from that time on may go too.
        pub fn answer(&self) -> Option<bool> {
            match self.0.load(Ordering::Acquire) {
                WAITS => None,
                answer => Some(answer == DONE),
            }
        }
    }

    impl AacOutput {
        /// Queues `frames`, several packets a buffer. `queued(start, end)` is told each buffer, and a frame
        /// with no data as one of no length: nothing plays there, and it is passed.
        pub fn enqueue_all(&self, mut frames: &[&CodedFrame], mut queued: impl FnMut(f64, f64)) -> Result<(), VtError> {
            objc2::rc::autoreleasepool(|_| {
                while let Some(first) = frames.first() {
                    let n = batch_len(frames, self.packet_seconds());
                    let (batch, rest) = frames.split_at(n.max(1));
                    let end = batch[batch.len() - 1];
                    let end = end.pts + end.duration;
                    if n == 0 {
                        queued(end, end);
                    } else {
                        self.enqueue_batch(batch)?;
                        queued(first.pts, end);
                    }
                    frames = rest;
                }
                Ok(())
            })
        }

        fn enqueue_batch(&self, batch: &[&CodedFrame]) -> Result<(), VtError> {
            let mut data = Vec::with_capacity(batch.iter().map(|f| f.data.len()).sum());
            let mut packets = Vec::with_capacity(batch.len());
            for frame in batch {
                packets.push(AudioStreamPacketDescription {
                    mStartOffset: data.len() as i64,
                    mVariableFramesInPacket: 0,
                    mDataByteSize: frame.data.len() as u32,
                });
                data.extend_from_slice(&frame.data);
            }
            let block = block_buffer(&data)?;
            let mut sample: *mut CMSampleBuffer = ptr::null_mut();
            // SAFETY: `packets` has one description for each of the `packets.len()` packets, all inside
            // `block`, and lives through the call, which copies it; the out-pointer is a local.
            let status = unsafe {
                CMAudioSampleBufferCreateReadyWithPacketDescriptions(
                    None,
                    &block,
                    self.format(),
                    packets.len() as isize,
                    cm_time(batch[0].pts),
                    packets.as_ptr(),
                    NonNull::from(&mut sample),
                )
            };
            // SAFETY: a Create call's result is ours to release, also with a failing status.
            let sample = NonNull::new(sample).map(|s| unsafe { CFRetained::from_raw(s) });
            let sample = sample
                .filter(|_| status == 0)
                .ok_or(VtError::Os("CMAudioSampleBufferCreateReadyWithPacketDescriptions", status))?;
            // SAFETY: plain call; the renderer retains what it queues.
            unsafe { self.renderer().enqueueSampleBuffer(&sample) };
            Ok(())
        }

        /// Takes back what is queued from `time` on, the start of a buffer; what is before plays on. The
        /// output refuses where it has decoded that far already. Asks and returns at once.
        pub fn cut_from(&self, time: f64) -> Cut {
            let answer = Arc::new(AtomicU8::new(WAITS));
            let told = answer.clone();
            objc2::rc::autoreleasepool(|_| {
                let handler = block2::RcBlock::new(move |done: objc2::runtime::Bool| {
                    told.store(if done.as_bool() { DONE } else { REFUSED }, Ordering::Release);
                });
                // SAFETY: the handler may be called on any thread, once; all it holds is an `Arc` of an
                // atomic. The renderer copies it, so it outlives this call.
                unsafe { self.renderer().flushFromSourceTime_completionHandler(cm_time(time), &handler) };
            });
            Cut(answer)
        }
    }
}

#[cfg(test)]
#[path = "audio_queue_tests.rs"]
mod tests;
