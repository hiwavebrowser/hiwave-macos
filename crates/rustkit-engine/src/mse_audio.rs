//! MSE AAC audio queue, seamless future-cut flush, and live hardware clock tracking.

#[cfg(target_os = "macos")]
use rustkit_media::mse::CodedFrame;
#[cfg(target_os = "macos")]
use std::collections::VecDeque;
#[cfg(target_os = "macos")]
use std::rc::Rc;

/// An attached MediaSource's sound: its AAC through an `AVSampleBufferAudioRenderer`
/// under a render synchronizer (`rustkit_media::audio_sync`), fed ahead of the position.
#[cfg(target_os = "macos")]
pub(crate) struct MseAudio {
    pub(crate) out: Rc<rustkit_media::audio_sync::AacOutput>,
    /// The AudioSpecificConfig it was made for.
    pub(crate) asc: Vec<u8>,
    /// Frames are queued up to here (the end of the last one queued).
    pub(crate) fed_to: f64,
    /// `(start_pts, end_pts)` of each enqueued `CMSampleBuffer` batch so future cuts can
    /// call `flushFromSourceTime` on an exact sample-buffer boundary without overlap.
    pub(crate) batches: VecDeque<(f64, f64)>,
    /// The position at the last tick: a seek back is a flush.
    pub(crate) last_t: f64,
    /// The element's seek count when it was last fed: any seek since is a flush.
    pub(crate) seeks: u64,
    /// The synchronizer's rate is not 0.
    pub(crate) running: bool,
    /// The (muted, volume) last given to the renderer.
    pub(crate) output: Option<(bool, f32)>,
    /// The rate the output was last started at: a change restarts it at once (R2 on #1832).
    pub(crate) rate: f32,
    /// Started at this position (`set_rate_at`), and when: the synchronizer's clock does
    /// not move until the audio output runs (about 0.15 s, more under load), and the
    /// element's position waits for it ([`MseAudio::start`]).
    pub(crate) starting: Option<(f64, std::time::Instant)>,
    /// The last wait ran out unheard (no device, a rate the output does not run at): a
    /// rate change does not wait for this output until its clock is seen moving again,
    /// so stepping through a speed menu does not hold the picture at each step
    /// (R2 6296962305 on #1832).
    pub(crate) unheard: bool,
    /// The position the output was last anchored at (`set_rate_at`): its clock past it
    /// means the output plays.
    pub(crate) anchored: f64,
    /// Last observed hardware audio clock value and wall-clock instant it moved, so
    /// `play_mse` can trust an actively advancing hardware clock across slow page turns
    /// while still falling back to wall time if CoreAudio ever stalls mid-playback.
    pub(crate) last_clock_moved: Option<(f64, std::time::Instant)>,
}

#[cfg(all(test, feature = "headless"))]
thread_local! {
    /// Tests: the MSE audio outputs' clocks never move (the feed does not start them), as
    /// an output with no device or no data does.
    pub(crate) static FROZEN_AUDIO_CLOCK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests: how the start waits ended, as (heard: the output's clock moved, capped:
    /// `MSE_AUDIO_START_WAIT` ran out).
    pub(crate) static AUDIO_START_ENDS: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
    /// Tests: the MSE audio output's clock and the element's position, read in the same
    /// turn (the last feed of a running output). A test that reads the position after a
    /// turn and the clock later sees the clock run on by the time between, times the rate.
    pub(crate) static MSE_AUDIO_TURN: std::cell::Cell<Option<(f64, f64)>> = const { std::cell::Cell::new(None) };
    /// Tests: how often what an output had queued was thrown away and queued again.
    pub(crate) static AUDIO_FLUSHES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// What an element's audio output says about its position this tick.
pub(crate) enum AudioStart {
    /// Not starting: the position moves on the page's clock.
    Free,
    /// Started, not heard yet: the position holds.
    Waiting,
    /// Heard from this position on: the position takes it.
    Heard(f64),
}

/// How long the position waits for an output that does not start (no device, a rate
/// the output does not run at) before it moves on its own.
#[cfg(target_os = "macos")]
const MSE_AUDIO_START_WAIT: std::time::Duration = std::time::Duration::from_millis(180);

/// How far ahead of the position audio is queued, in seconds of play.
#[cfg(target_os = "macos")]
pub(crate) const MSE_AUDIO_AHEAD: f64 = 10.0;

#[cfg(target_os = "macos")]
pub(crate) enum AudioRefill {
    None,
    Full,
    From(f64),
}

#[cfg(target_os = "macos")]
impl MseAudio {
    /// Whether the output started since [`MseAudio::starting`] was set.
    pub(crate) fn start(&mut self) -> AudioStart {
        let Some((anchor, since)) = self.starting else {
            return AudioStart::Free;
        };
        let now = self.out.time();
        if now.is_finite() && now > anchor + 1e-3 {
            self.starting = None;
            #[cfg(all(test, feature = "headless"))]
            AUDIO_START_ENDS.with(|e| e.set((e.get().0 + 1, e.get().1)));
            return AudioStart::Heard(now);
        }
        if since.elapsed() >= MSE_AUDIO_START_WAIT {
            self.starting = None;
            self.unheard = true;
            #[cfg(all(test, feature = "headless"))]
            AUDIO_START_ENDS.with(|e| e.set((e.get().0, e.get().1 + 1)));
            return AudioStart::Free;
        }
        AudioStart::Waiting
    }

    /// Reads the live hardware audio clock when audio is actively advancing, returning
    /// `(clock_time, fed_to)`. Returns `None` if CoreAudio is stopped, starting, unheard,
    /// not rendering, or stalled for >= 250 ms of wall time.
    pub(crate) fn live_clock(&mut self) -> Option<(f64, f64)> {
        if !(self.running && self.starting.is_none() && !self.unheard && self.out.rendering()) {
            return None;
        }
        let ac = self.out.time();
        if !ac.is_finite() || ac < 0.0 {
            return None;
        }
        let now_inst = std::time::Instant::now();
        let moving = match self.last_clock_moved {
            Some((prev, since)) if ac <= prev + 1e-3 => {
                now_inst.saturating_duration_since(since) < std::time::Duration::from_millis(250)
            }
            _ => {
                self.last_clock_moved = Some((ac, now_inst));
                true
            }
        };
        moving.then_some((ac, self.fed_to))
    }

    /// How to reconcile the renderer's queued audio against playback position `t` and any
    /// `cut` from `remove()` or an overlapping append.
    pub(crate) fn refill_kind(&mut self, t: f64, seeks: u64, cut: Option<f64>) -> AudioRefill {
        while self.batches.front().is_some_and(|&(_, end)| end <= t - 0.5) {
            self.batches.pop_front();
        }
        if self.seeks != seeks
            || t + 0.05 < self.last_t
            || t > self.fed_to + 0.05
            || self.out.time() > t + 0.25
        {
            return AudioRefill::Full;
        }
        let Some(at) = cut.filter(|at| *at < self.fed_to) else {
            return AudioRefill::None;
        };
        let flush_at = self
            .batches
            .iter()
            .find(|&&(_, end)| end > at + 1e-6)
            .map(|&(start, _)| start)
            .unwrap_or(at);
        if self.running && flush_at >= t + 0.25 {
            AudioRefill::From(flush_at)
        } else {
            AudioRefill::Full
        }
    }

    /// Tries a seamless partial flush from `flush_at` (keeping playback running uninterrupted),
    /// returning `true` on success or `false` if the caller must fall back to a full `seek(t)`.
    pub(crate) fn try_flush_from(&mut self, flush_at: f64) -> bool {
        if !self.out.flush_from(flush_at) {
            return false;
        }
        #[cfg(all(test, feature = "headless"))]
        AUDIO_FLUSHES.with(|c| c.set(c.get() + 1));
        while self.batches.back().is_some_and(|&(start, _)| start >= flush_at - 1e-6) {
            self.batches.pop_back();
        }
        self.fed_to = flush_at;
        true
    }

    pub(crate) fn enqueue_new(&mut self, frames: &[&CodedFrame]) {
        let fed_to = self.fed_to;
        let fresh: Vec<&CodedFrame> = frames
            .iter()
            .copied()
            .filter(|f| f.pts >= fed_to - 1e-6)
            .collect();
        if fresh.is_empty() {
            return;
        }
        let _ = self.out.enqueue_batches(&fresh, |start, end| {
            self.batches.push_back((start, end));
            self.fed_to = end;
        });
    }
}

#[cfg(target_os = "macos")]
impl Drop for MseAudio {
    fn drop(&mut self) {
        // No sound after the element lets go of its MediaSource.
        self.out.pause();
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) struct MseAudio;

#[cfg(not(target_os = "macos"))]
impl MseAudio {
    pub(crate) fn start(&mut self) -> AudioStart {
        AudioStart::Free
    }
}
