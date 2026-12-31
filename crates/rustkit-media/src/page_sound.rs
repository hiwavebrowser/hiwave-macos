//! A page's sound, for the thread that shows the page's window.
//!
//! The page's own thread queues sound seconds ahead (`rustkit_media::audio_sync`), so what is
//! queued plays on while that thread is busy. The window cannot wait for it: when the page is
//! closed or muted it stops the outputs' clocks itself, at once ([`PageSound::stop`]); when the page
//! is left, only if the page's thread does not get to that ([`PageSound::stop_if_held`]), since a
//! page plays on until the next one commits, and goes on when the load was a download. The page's
//! thread cannot start a clock before it got to what the window stopped it for
//! ([`PageSound::got_to_one`]).
//!
//! Only the clock is touched from there. AVFoundation declares `AVSampleBufferRenderSynchronizer`
//! sendable between threads and `AVSampleBufferAudioRenderer` not (`NS_SWIFT_SENDABLE` and
//! `NS_SWIFT_NONSENDABLE` in their headers): flushing and muting the renderer stay the page's.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

/// How long the page's thread may take to get to a navigation before its sound stops.
const HELD: Duration = Duration::from_millis(300);

/// What clocks an output: it is heard while the clock runs.
pub trait Clock: Send + Sync {
    /// Runs from `time` (seconds) at `rate`.
    fn run(&self, rate: f32, time: f64);
    fn stop(&self);
}

/// The clocks of one page's outputs.
#[derive(Default)]
pub struct PageSound(Mutex<State>);

#[derive(Default)]
struct State {
    /// How many commands that end the page's sound the window has sent; they are taken in order.
    sent: u64,
    /// How many of them the page got to.
    got_to: u64,
    /// Silent until the page got to this one.
    silent_until: u64,
    clocks: Vec<Weak<dyn Clock>>,
}

impl State {
    fn silent(&self) -> bool {
        self.got_to < self.silent_until
    }

    /// Nothing, if the page got to `command` already.
    fn stop_for(&mut self, command: u64) {
        if self.got_to < command {
            self.silent_until = self.silent_until.max(command);
            for clock in self.clocks.iter().filter_map(Weak::upgrade) {
                clock.stop();
            }
        }
    }
}

impl PageSound {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn add(&self, clock: &Arc<dyn Clock>) {
        let clocks = &mut self.state().clocks;
        clocks.retain(|clock| clock.strong_count() > 0);
        clocks.push(Arc::downgrade(clock));
    }

    /// The page starts `clock`. Refused (false) while the window keeps the page silent. Under the
    /// lock: a stop that comes while the clock is being started stops it after that.
    pub fn run(&self, clock: &dyn Clock, rate: f32, time: f64) -> bool {
        let state = self.state();
        if !state.silent() {
            clock.run(rate, time);
        }
        !state.silent()
    }

    /// The window sends a command that ends the sound now.
    pub fn stop(&self) {
        let mut state = self.state();
        state.sent += 1;
        let command = state.sent;
        state.stop_for(command);
    }

    /// The window sends a command that ends the sound in the page's own time, unless the page's
    /// thread is held and does not get to it.
    pub fn stop_if_held(self: &Arc<Self>) {
        let mut state = self.state();
        state.sent += 1;
        let command = state.sent;
        if state.clocks.iter().all(|clock| clock.strong_count() == 0) {
            // Nothing plays now; what a busy page starts later is refused.
            state.silent_until = command;
            return;
        }
        let page = Arc::clone(self);
        let wait = std::thread::Builder::new().name("page-sound".into()).spawn(move || {
            std::thread::sleep(HELD);
            page.state().stop_for(command);
        });
        if wait.is_err() {
            state.stop_for(command);
        }
    }

    /// The page got to the next of those commands. What still plays then is started again by the
    /// page's next turn.
    pub fn got_to_one(&self) {
        let mut state = self.state();
        state.got_to = state.sent.min(state.got_to + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    /// Its rate; `run` reports that it began and takes its time.
    #[derive(Default)]
    struct Slow {
        rate: Mutex<f32>,
        began: Option<mpsc::Sender<()>>,
    }

    impl Clock for Slow {
        fn run(&self, rate: f32, _: f64) {
            if let Some(began) = &self.began {
                began.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(100));
            }
            *self.rate.lock().unwrap() = rate;
        }
        fn stop(&self) {
            *self.rate.lock().unwrap() = 0.0;
        }
    }

    #[test]
    fn a_stop_holds_until_the_page_got_to_it() {
        let (page, slow) = (PageSound::default(), Arc::new(Slow::default()));
        let clock: Arc<dyn Clock> = slow.clone();
        let rate = || *slow.rate.lock().unwrap();
        page.add(&clock);
        assert!(page.run(&*clock, 1.0, 0.0) && rate() == 1.0);
        page.stop();
        page.stop();
        assert_eq!(rate(), 0.0);
        page.got_to_one();
        assert!(!page.run(&*clock, 1.0, 0.0), "started with one stop of two still to come");
        assert_eq!(rate(), 0.0);
        page.got_to_one();
        assert!(page.run(&*clock, 1.5, 0.0) && rate() == 1.5);
    }

    /// The tab closes while the page's thread is inside the start of an output.
    #[test]
    fn a_stop_during_a_start_is_not_overtaken() {
        let (began, has_begun) = mpsc::channel();
        let slow = Arc::new(Slow { began: Some(began), ..Default::default() });
        let clock: Arc<dyn Clock> = slow.clone();
        let page = Arc::new(PageSound::default());
        page.add(&clock);
        let starting = {
            let (page, clock) = (page.clone(), clock.clone());
            std::thread::spawn(move || page.run(&*clock, 1.0, 0.0))
        };
        has_begun.recv().unwrap();
        page.stop();
        assert!(starting.join().unwrap());
        assert_eq!(*slow.rate.lock().unwrap(), 0.0, "it plays on after the stop");
    }
    #[test]
    fn a_page_that_is_left_plays_on_unless_it_is_held() {
        let (page, slow) = (Arc::new(PageSound::default()), Arc::new(Slow::default()));
        let clock: Arc<dyn Clock> = slow.clone();
        let rate = || *slow.rate.lock().unwrap();
        page.add(&clock);
        page.run(&*clock, 1.0, 0.0);
        page.stop_if_held();
        page.got_to_one();
        std::thread::sleep(HELD * 2);
        assert_eq!(rate(), 1.0, "the page got to it: its sound is the page's");
        page.stop_if_held();
        assert_eq!(rate(), 1.0);
        let asked = std::time::Instant::now();
        while rate() != 0.0 {
            assert!(asked.elapsed() < Duration::from_secs(30), "never stopped");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(asked.elapsed() > HELD / 2);
        assert!(!page.run(&*clock, 1.0, 0.0), "started again while the page is held");
        page.got_to_one();
        assert!(page.run(&*clock, 1.0, 0.0), "a download: the page is still there");
    }
}
