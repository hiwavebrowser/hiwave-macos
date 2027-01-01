//! An attached MediaSource's sound as the element sees it: the output, what is queued in it, and how far it is
//! heard. `media::MediaElements::feed_mse_audio` feeds it, and `play_mse` takes the position from it.

#[cfg(target_os = "macos")]
use crate::mse_sound_queue::SoundQueue;
#[cfg(target_os = "macos")]
use std::rc::Rc;

/// How far ahead of the position audio is queued, in seconds of play. It is all the sound there
/// is while the page's thread is busy with something else: a big page holds it for several
/// seconds (8.7 s seen while a video played), and Chrome's sound does not depend on it. As coded
/// AAC, 10 s are at most about 0.4 MB. What it must not do is outlive what the page wants:
/// [`MseAudio::must_refill`], [`rustkit_media::mse::Sound`].
#[cfg(target_os = "macos")]
pub(crate) const MSE_AUDIO_AHEAD: f64 = 10.0;

/// An attached MediaSource's sound: its AAC through an `AVSampleBufferAudioRenderer`
/// under a render synchronizer (`rustkit_media::audio_sync`), fed ahead of the position.
#[cfg(target_os = "macos")]
pub(crate) struct MseAudio {
    pub(crate) out: Rc<rustkit_media::audio_sync::AacOutput>,
    /// The AudioSpecificConfig it was made for.
    pub(crate) asc: Vec<u8>,
    /// Frames are queued up to here (the end of the last one queued).
    pub(crate) fed_to: f64,
    /// The buffers it is queued in, and a cut that is under way.
    pub(crate) queue: SoundQueue,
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
    /// The output's clock when it was last seen to have moved, and the page's then ([`MseAudio::heard_at`]).
    pub(crate) moved: (f64, f64),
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

    /// How far the sound is heard, which is where the position is: the output does not wait for the page's
    /// thread. `now` is the page's clock. `None` where nothing is heard and that clock counts: the output
    /// is stopped, starting or stalled, or is past all that was queued. It is told once where that ends,
    /// before the position passes it: if there is more by now, it is heard from there.
    pub(crate) fn heard_at(&mut self, t: f64, now: f64) -> Option<f64> {
        if !self.running || self.starting.is_some() || self.unheard || !self.out.rendering() {
            return None;
        }
        let clock = self.out.time();
        if clock != self.moved.0 {
            self.moved = (clock, now);
        }
        if !clock.is_finite() || now - self.moved.1 > 0.25 {
            return None;
        }
        (clock <= self.fed_to || self.fed_to > t).then_some(clock.min(self.fed_to))
    }

    /// How far the position goes by this output's clock alone, a `pause()` in the turn that follows included.
    /// `None`: by the page's.
    pub(crate) fn leads_to(&self) -> Option<f64> {
        (self.running && !self.unheard && self.out.rendering()).then_some(self.fed_to)
    }

    /// Whether what is queued is not what plays from `t` on: a seek, a jump back, a position past
    /// all of it, or a clock that ran on over sound that was not there (the data ran out, or a pause,
    /// while the page's thread was busy).
    pub(crate) fn must_refill(&self, t: f64, seeks: u64) -> bool {
        self.seeks != seeks
            || t + 0.05 < self.last_t
            || t > self.fed_to + 0.05
            || self.out.time() > t + 0.25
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

    pub(crate) fn heard_at(&mut self, _: f64, _: f64) -> Option<f64> {
        None
    }

    pub(crate) fn leads_to(&self) -> Option<f64> {
        None
    }
}
