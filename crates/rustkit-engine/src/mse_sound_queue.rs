//! What of a MediaSource's sound is in the output, and what becomes of it when the page removes or replaces
//! sound that is queued: the output takes back that part and plays on. Only where it cannot is everything
//! thrown away and queued again from the position, which is heard as a break.

use rustkit_media::mse::CodedFrame;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// A cut nearer to what is heard is not tried. Measured at rates 1 and 2: an output that has just started refuses
/// one nearer than 1.9 to 2.2 s, which it has decoded; where an earlier cut set that back it takes one 0.06 s
/// ahead. It answers in 1 to 5 ms either way, so to ask in vain costs one step.
const NEAR: f64 = 0.25;

/// What is still asked back, or waits to be, is not left to the output when it is so near to what is heard:
/// it would be heard before the answer. In seconds of the clock on the wall.
const LATE: f64 = 0.25;

/// An output that does not answer for so long is given up, for a new one.
const ANSWER: Duration = Duration::from_secs(1);

/// Whether the sound asked back went; `None`: no answer yet.
type Answer = Box<dyn Fn() -> Option<bool>>;

pub(crate) trait Output {
    /// Its clock.
    fn time(&self) -> f64;
    /// Asks back what is queued from there on, the start of a buffer.
    fn cut_from(&self, at: f64) -> Answer;
    /// Queues `frames` and tells each buffer's start and end. False: not all of them went in.
    fn enqueue(&self, frames: &[&CodedFrame], queued: &mut dyn FnMut(f64, f64)) -> bool;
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

    fn enqueue(&self, frames: &[&CodedFrame], queued: &mut dyn FnMut(f64, f64)) -> bool {
        self.enqueue_all(frames, queued).is_ok()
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
    /// `fed_to`: where the queue ends; `rate`: how fast the output is heard, 0 if it is not.
    pub(crate) fn step(&mut self, out: &impl Output, cut: Option<f64>, t: f64, fed_to: &mut f64, rate: f64) -> Queue {
        while self.buffers.front().is_some_and(|b| b.1 < t - 0.5) {
            self.buffers.pop_front();
        }
        self.gone = cut.into_iter().chain(self.gone).reduce(f64::min);
        let heard = t.max(out.time());
        if let Some(asked) = &self.asked {
            match (asked.answer)() {
                None if asked.since.elapsed() > ANSWER => return Queue::Lost,
                None => {
                    let gone = self.gone.filter(|at| at < fed_to);
                    let late = heard + LATE * rate.max(1.0);
                    let soon = gone.into_iter().chain((!asked.emptied).then_some(asked.at)).any(|at| at < late);
                    return if soon { Queue::Refill } else { Queue::Goes };
                }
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
        if rate == 0.0 || at < heard + NEAR {
            return Queue::Refill;
        }
        self.asked = Some(Asked { answer: out.cut_from(at), at, since: Instant::now(), emptied: false });
        self.buffers.retain(|b| b.0 < at - 1e-6);
        *fed_to = at;
        Queue::Goes
    }

    /// Tests: nothing the page took away is in the output.
    #[cfg(all(test, feature = "headless", target_os = "macos"))]
    pub(crate) fn settled(&self) -> bool {
        self.gone.is_none() && self.asked.as_ref().is_none_or(|a| a.emptied)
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

    /// Queues what of `frames` is not queued yet. `t`: the position.
    pub(crate) fn feed(&mut self, out: &impl Output, frames: &[&CodedFrame], t: f64, fed_to: &mut f64) {
        let limit = self.limit();
        let from = frames.partition_point(|f| f.pts < *fed_to - 1e-6);
        let to = frames.partition_point(|f| f.pts + f.duration <= limit + 1e-6).max(from);
        let mut queued = |start, end| {
            if start < end {
                self.buffers.push_back((start, end));
            }
            *fed_to = end;
        };
        // Whether an output plays the rest of a buffer that starts before its clock is not told anywhere: what
        // starts before the position goes packet by packet.
        let (before, rest) = frames[from..to].split_at(frames[from..to].partition_point(|f| f.pts < t - 1e-6));
        // What does not go in is tried again in the next step.
        if before.chunks(1).all(|packet| out.enqueue(packet, &mut queued)) {
            out.enqueue(rest, &mut queued);
        }
    }
}

#[cfg(test)]
#[path = "tests/mse_sound_queue_tests.rs"]
mod tests;
