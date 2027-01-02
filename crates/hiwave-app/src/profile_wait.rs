//! COOKIE-LOCK: the order of things while another HiWave has the saved cookies and the site data.
//!
//! One wait at a time takes both over: the cookies first, then the site data, which the other one closed before them. What
//! turns keeping them off, or quits, ends the wait first ([`ProfileWait::end`]) and then closes the site data
//! ([`ProfileWait::in_order`]), so that nothing opens it again behind that.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

#[derive(Default)]
struct State {
    /// Ends the wait under way, when there is one.
    stop: Option<Arc<AtomicBool>>,
    /// The cookies are decided and the site data was tried once: pages do not wait for the rest.
    decided: bool,
    /// Told when a wait that had been shown to the user ended, and whether with the cookies taken over.
    shown: Option<Box<dyn FnOnce(bool) + Send>>,
}

pub(crate) struct ProfileWait {
    state: Mutex<State>,
    over: Condvar,
    /// Held by who opens or closes the site data.
    order: Mutex<()>,
}

impl ProfileWait {
    pub(crate) const fn new() -> Self {
        Self { state: Mutex::new(State { stop: None, decided: false, shown: None }), over: Condvar::new(), order: Mutex::new(()) }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A wait begins: set the answer to end it.
    pub(crate) fn begin(&self) -> Arc<AtomicBool> {
        self.end();
        let stop = Arc::new(AtomicBool::new(false));
        *self.state() = State { stop: Some(stop.clone()), decided: false, shown: None };
        stop
    }

    /// Whether the cookies are still waited for.
    pub(crate) fn for_cookies(&self) -> bool {
        let state = self.state();
        state.stop.is_some() && !state.decided
    }

    /// Whether the site data will be opened when it is free.
    pub(crate) fn for_site_data(&self) -> bool {
        self.state().stop.is_some()
    }

    /// The other HiWave let go of the cookies; on the thread of the wait that `stop` ends. `take` puts them where the app
    /// has them, or says that they cannot be used. `open` opens the site data, whether they can or not: false while
    /// somebody has it, and then it is tried again every `pause`.
    pub(crate) fn freed(&self, stop: &Arc<AtomicBool>, take: impl FnOnce() -> bool, mut open: impl FnMut() -> bool, pause: Duration) {
        let stopped = || stop.load(Ordering::Acquire);
        let taken = {
            let _order = self.order.lock().unwrap_or_else(|e| e.into_inner());
            !stopped() && take()
        };
        loop {
            let opened = {
                let _order = self.order.lock().unwrap_or_else(|e| e.into_inner());
                if stopped() {
                    return;
                }
                open()
            };
            let mut state = self.state();
            if stopped() {
                return;
            }
            state.decided = true;
            let shown = state.shown.take();
            if opened {
                *state = State::default();
            }
            drop(state);
            self.over.notify_all();
            if let Some(tell) = shown {
                tell(taken);
            }
            if opened {
                return;
            }
            std::thread::sleep(pause);
        }
    }

    /// End the wait, if one is under way. Returns at once: an opening may still be at work, see [`Self::in_order`].
    pub(crate) fn end(&self) {
        let mut state = self.state();
        // Under the lock, so that who reads the state knows whether it is still its own.
        if let Some(stop) = &state.stop {
            stop.store(true, Ordering::Release);
        }
        *state = State::default();
        drop(state);
        self.over.notify_all();
    }

    /// Do `f` when no wait is opening the site data.
    pub(crate) fn in_order<R>(&self, f: impl FnOnce() -> R) -> R {
        let _order = self.order.lock().unwrap_or_else(|e| e.into_inner());
        f()
    }

    /// Wait up to `limit` for the cookies. False when they are still not decided: `freed` is then called once they are,
    /// with whether they can be used.
    pub(crate) fn ready(&self, limit: Duration, freed: impl FnOnce(bool) + Send + 'static) -> bool {
        let waits = |state: &mut State| state.stop.is_some() && !state.decided;
        let (mut state, _) = self.over.wait_timeout_while(self.state(), limit, waits).unwrap_or_else(|e| e.into_inner());
        let ready = !waits(&mut state);
        if !ready {
            state.shown = Some(Box::new(freed));
        }
        ready
    }
}

/// Do `f` on a thread of its own and wait up to `limit` for it: at exit nothing may take longer. `None` when it did.
pub(crate) fn within<R: Send + 'static>(limit: Duration, f: impl FnOnce() -> R + Send + 'static) -> Option<R> {
    let (tell, done) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("hiwave-exit".into()).spawn(move || tell.send(f())).ok()?;
    done.recv_timeout(limit).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    const LONG: Duration = Duration::from_secs(20);
    const SHORT: Duration = Duration::from_millis(5);

    /// A wait whose other window lets go now: what `open` answers comes from the test, which hears of each try.
    fn freed(wait: &Arc<ProfileWait>, usable: bool) -> (mpsc::Receiver<&'static str>, mpsc::Sender<bool>, std::thread::JoinHandle<()>) {
        let (stop, wait) = (wait.begin(), wait.clone());
        let ((say, said), (answer, answers)) = (mpsc::channel(), mpsc::channel());
        let thread = std::thread::spawn(move || {
            let opens = say.clone();
            let take = move || {
                say.send("cookies").unwrap();
                usable
            };
            let open = move || {
                opens.send("site data").unwrap();
                answers.recv().unwrap()
            };
            wait.freed(&stop, take, open, SHORT);
        });
        (said, answer, thread)
    }

    #[test]
    fn pages_wait_until_the_site_data_was_tried_too() {
        for usable in [true, false] {
            let wait = Arc::new(ProfileWait::new());
            let (said, answer, thread) = freed(&wait, usable);
            assert_eq!([said.recv_timeout(LONG).unwrap(), said.recv_timeout(LONG).unwrap()], ["cookies", "site data"]);
            assert!(wait.for_cookies() && wait.for_site_data(), "it is being opened");
            let (tell, told) = mpsc::channel();
            assert!(!wait.ready(SHORT, move |usable| tell.send(usable).unwrap()));
            answer.send(true).unwrap();
            thread.join().unwrap();
            assert!(wait.ready(LONG, |_| ()) && !wait.for_site_data());
            assert_eq!(told.try_recv(), Ok(usable), "the user hears what became of the cookies");
        }
    }

    #[test]
    fn site_data_that_a_third_window_has_is_tried_again() {
        let wait = Arc::new(ProfileWait::new());
        let (said, answer, thread) = freed(&wait, true);
        answer.send(false).unwrap();
        assert!(wait.ready(LONG, |_| ()), "pages do not wait for the third one");
        assert!(!wait.for_cookies() && wait.for_site_data());
        answer.send(false).unwrap();
        answer.send(true).unwrap();
        thread.join().unwrap();
        assert_eq!(said.iter().collect::<Vec<_>>(), ["cookies", "site data", "site data", "site data"]);
        assert!(!wait.for_site_data());
    }

    /// Turning it off, or quitting: what is at work ends first, and nothing is opened after that.
    #[test]
    fn nothing_is_opened_behind_the_end_of_a_wait() {
        let wait = Arc::new(ProfileWait::new());
        let (said, answer, thread) = freed(&wait, true);
        while said.recv_timeout(LONG).unwrap() != "site data" {}
        wait.end();
        let (closing, other) = (wait.clone(), said);
        let closer = std::thread::spawn(move || closing.in_order(|| other.try_iter().count()));
        answer.send(false).unwrap();
        assert_eq!(closer.join().unwrap(), 0);
        drop(answer);
        thread.join().expect("no further try, which would find no answer");
        assert!(!wait.for_site_data() && wait.ready(SHORT, |_| ()));

        // Ended before the cookies were free.
        let wait = ProfileWait::new();
        let stop = wait.begin();
        wait.end();
        wait.freed(&stop, || panic!("cookies"), || panic!("site data"), SHORT);
    }

    #[test]
    fn a_closing_that_takes_too_long_is_left() {
        let (go, wait) = mpsc::channel::<()>();
        assert_eq!(within(SHORT, move || wait.recv().is_ok()), None);
        drop(go);
        assert_eq!(within(LONG, || 1), Some(1));
    }
}
