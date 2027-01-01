//! What of a MediaSource's sound is in the output, and what becomes of it when the page removes or replaces
//! sound that is queued: the output takes back that part and plays on. Only where it cannot is everything
//! thrown away and queued again from the position, which is heard as a break.

use rustkit_media::mse::CodedFrame;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// A cut nearer to what is heard is not tried. The output refuses more than that: what it has decoded, about
/// two seconds.
const NEAR: f64 = 0.25;

/// An output that does not answer for so long is given up, for a new one.
const ANSWER: Duration = Duration::from_secs(1);

/// Whether the sound asked back went; `None`: no answer yet.
type Answer = Box<dyn Fn() -> Option<bool>>;

pub(crate) trait Output {
    /// Its clock.
    fn time(&self) -> f64;
    /// Asks back what is queued from there on, the start of a buffer.
    fn cut_from(&self, at: f64) -> Answer;
    /// Queues `frames` and tells each buffer's start and end.
    fn enqueue(&self, frames: &[&CodedFrame], queued: &mut dyn FnMut(f64, f64));
}

#[cfg(target_os = "macos")]
impl Output for rustkit_media::audio_sync::AacOutput {
    fn time(&self) -> f64 {
        self.time()
    }

    fn cut_from(&self, at: f64) -> Answer {
        let cut = self.cut_from(at);
        Box::new(move || cut.answer())
    }

    fn enqueue(&self, frames: &[&CodedFrame], queued: &mut dyn FnMut(f64, f64)) {
        // What did not go in is tried again in the next step.
        let _ = self.enqueue_all(frames, queued);
    }
}

/// What the feed has to do with the output.
#[derive(Debug, PartialEq)]
pub(crate) enum Queue {
    /// Queue on from where it ends.
    Goes,
    /// Empty it, and queue from the position.
    Refill,
    /// Make another.
    Lost,
}

/// Asked for, not answered: nothing may be queued from `at` on, or it might go too.
struct Asked {
    answer: Answer,
    at: f64,
    since: Instant,
    /// The output was emptied since: a refusal no longer matters.
    emptied: bool,
}

#[derive(Default)]
pub(crate) struct SoundQueue {
    /// (start, end) of the buffers queued: a cut is at the start of one.
    buffers: VecDeque<(f64, f64)>,
    asked: Option<Asked>,
    /// Sound from here on went while an answer was waited for.
    gone: Option<f64>,
}

impl SoundQueue {
    /// The start of each step. `cut`: sound from there on is not the page's any more; `t`: the position;
    /// `fed_to`: where the queue ends; `plays`: the output is heard.
    pub(crate) fn step(&mut self, out: &impl Output, cut: Option<f64>, t: f64, fed_to: &mut f64, plays: bool) -> Queue {
        while self.buffers.front().is_some_and(|b| b.1 < t - 0.5) {
            self.buffers.pop_front();
        }
        self.gone = cut.into_iter().chain(self.gone).reduce(f64::min);
        if let Some(asked) = &self.asked {
            match (asked.answer)() {
                None if asked.since.elapsed() > ANSWER => return Queue::Lost,
                None => return Queue::Goes,
                Some(went) => {
                    let refused = !went && !asked.emptied;
                    self.asked = None;
                    if refused {
                        return Queue::Refill;
                    }
                }
            }
        }
        let Some(gone) = self.gone.take().filter(|at| at < fed_to) else {
            return Queue::Goes;
        };
        // The buffer that plays there goes as a whole; what of it is still the page's is queued again.
        let at = self.buffers.iter().find(|b| b.1 > gone + 1e-6).map_or(gone, |b| b.0);
        if !plays || at < t.max(out.time()) + NEAR {
            return Queue::Refill;
        }
        self.asked = Some(Asked { answer: out.cut_from(at), at, since: Instant::now(), emptied: false });
        self.buffers.retain(|b| b.0 < at - 1e-6);
        *fed_to = at;
        Queue::Goes
    }

    /// Everything queued was thrown away.
    pub(crate) fn emptied(&mut self) {
        self.buffers.clear();
        self.gone = None;
        if let Some(asked) = &mut self.asked {
            asked.emptied = true;
        }
    }

    /// Sound may be queued up to here.
    pub(crate) fn limit(&self) -> f64 {
        self.asked.as_ref().map_or(f64::INFINITY, |a| a.at)
    }

    /// Queues what of `frames` is not queued yet.
    pub(crate) fn feed(&mut self, out: &impl Output, frames: &[&CodedFrame], fed_to: &mut f64) {
        let limit = self.limit();
        let from = frames.partition_point(|f| f.pts < *fed_to - 1e-6);
        let to = frames.partition_point(|f| f.pts + f.duration <= limit + 1e-6).max(from);
        out.enqueue(&frames[from..to], &mut |start, end| {
            if start < end {
                self.buffers.push_back((start, end));
            }
            *fed_to = end;
        });
    }
}

#[cfg(test)]
#[path = "tests/mse_sound_queue_tests.rs"]
mod tests;
