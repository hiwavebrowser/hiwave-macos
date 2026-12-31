//! A page's sound, for the thread that shows the page's window.
//!
//! The page's own thread queues sound seconds ahead (`rustkit_media::audio_sync`), so what is
//! queued plays on while that thread is busy. When the page is left, closed or muted meanwhile, the
//! window cannot wait for it: it stops the outputs' clocks itself ([`PageSound::stop`]), and the
//! page's thread cannot start one until it has done what the window asked ([`PageSound::resume`]).
//!
//! Only the clock is touched from there. AVFoundation declares `AVSampleBufferRenderSynchronizer`
//! sendable between threads and `AVSampleBufferAudioRenderer` not (`NS_SWIFT_SENDABLE` and
//! `NS_SWIFT_NONSENDABLE` in their headers): flushing and muting the renderer stay the page's.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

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
    /// How many of the window's stops the page has not got to yet.
    stops: usize,
    clocks: Vec<Weak<dyn Clock>>,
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

    /// The page starts `clock`. Refused (false) while a stop holds. Under the lock: a stop that
    /// comes while the clock is being started stops it after that.
    pub fn run(&self, clock: &dyn Clock, rate: f32, time: f64) -> bool {
        let state = self.state();
        if state.stops == 0 {
            clock.run(rate, time);
        }
        state.stops == 0
    }

    /// Silence, from any thread, at once and until the [`PageSound::resume`] for it.
    pub fn stop(&self) {
        let mut state = self.state();
        state.stops += 1;
        for clock in state.clocks.iter().filter_map(Weak::upgrade) {
            clock.stop();
        }
    }

    /// The page got to what one [`PageSound::stop`] was for. What still plays is started by the
    /// page's next turn.
    pub fn resume(&self) {
        let mut state = self.state();
        state.stops = state.stops.saturating_sub(1);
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
        page.resume();
        assert!(!page.run(&*clock, 1.0, 0.0), "started with one stop of two still to come");
        assert_eq!(rate(), 0.0);
        page.resume();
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
}
