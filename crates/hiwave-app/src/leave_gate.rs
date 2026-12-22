//! "Leave site?": what the user asked for waits here while the page (or pages) it would end are asked
//! ([`rustkit_engine::ContentThread::ask_to_leave`]). Only a page that can hear `beforeunload` is asked, so
//! everything else goes ahead at once.
//!
//! A page never holds the browser up: one that has not answered within [`PATIENCE`], and shows no question, is
//! left. While a question shows, the browser waits for the user.

use std::time::{Duration, Instant};
use tokio::sync::oneshot::{error::TryRecvError, Receiver};

/// How long a page may take to say whether it wants to ask. Its listeners get one second.
pub(crate) const PATIENCE: Duration = Duration::from_millis(1500);

struct Waiting<A> {
    action: A,
    answers: Vec<Receiver<bool>>,
    since: Instant,
}

/// What became of a waiting action.
#[derive(Debug, PartialEq)]
pub(crate) enum Outcome<A> {
    Go(A),
    /// The user chose to stay.
    Stay(A),
}

pub(crate) struct LeaveGate<A>(Option<Waiting<A>>);

impl<A> LeaveGate<A> {
    pub(crate) fn new() -> Self {
        Self(None)
    }

    /// `action` now, if no page has to be asked; else it waits, and [`Self::poll`] gives it back. One that comes
    /// while another waits takes its place: the user changed their mind.
    pub(crate) fn admit(&mut self, action: A, answers: Vec<Receiver<bool>>, now: Instant) -> Option<A> {
        if answers.is_empty() {
            self.0 = None;
            return Some(action);
        }
        self.0 = Some(Waiting { action, answers, since: now });
        None
    }

    pub(crate) fn waiting(&self) -> bool {
        self.0.is_some()
    }

    /// `question`: a page's "Leave site?" is on the screen.
    pub(crate) fn poll(&mut self, now: Instant, question: bool) -> Option<Outcome<A>> {
        let waiting = self.0.as_mut()?;
        if question {
            waiting.since = now;
        }
        let mut stay = false;
        waiting.answers.retain_mut(|answer| match answer.try_recv() {
            Ok(leave) => {
                stay |= !leave;
                false
            }
            // Its thread is gone: nothing to lose there.
            Err(TryRecvError::Closed) => false,
            Err(TryRecvError::Empty) => true,
        });
        let done = stay || waiting.answers.is_empty() || now.duration_since(waiting.since) >= PATIENCE;
        // Dropping the receivers tells a page that answers late that nobody waits.
        let waiting = if done { self.0.take()? } else { return None };
        Some(if stay { Outcome::Stay(waiting.action) } else { Outcome::Go(waiting.action) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::oneshot::channel;

    #[test]
    fn with_nobody_to_ask_it_goes_ahead_at_once() {
        let mut gate = LeaveGate::new();
        assert_eq!(gate.admit("close", Vec::new(), Instant::now()), Some("close"));
        assert!(!gate.waiting());
    }

    #[test]
    fn it_waits_for_every_page_and_one_that_stays_is_enough() {
        let now = Instant::now();
        let mut gate = LeaveGate::new();
        let ((a, ra), (b, rb)) = (channel(), channel());
        assert_eq!(gate.admit("quit", vec![ra, rb], now), None);
        a.send(true).unwrap();
        assert_eq!(gate.poll(now, false), None);
        b.send(true).unwrap();
        assert_eq!(gate.poll(now, false), Some(Outcome::Go("quit")));

        let ((_open, ra), (b, rb)) = (channel::<bool>(), channel());
        gate.admit("quit", vec![ra, rb], now);
        b.send(false).unwrap();
        assert_eq!(gate.poll(now, false), Some(Outcome::Stay("quit")));
        assert!(!gate.waiting());
    }

    #[test]
    fn a_page_that_hangs_or_is_gone_holds_nothing_up() {
        let now = Instant::now();
        let mut gate = LeaveGate::new();
        let (hung, answer) = channel::<bool>();
        gate.admit("close", vec![answer], now);
        assert_eq!(gate.poll(now + PATIENCE / 2, false), None);
        assert_eq!(gate.poll(now + PATIENCE, false), Some(Outcome::Go("close")));
        assert!(hung.is_closed(), "the page learns that nobody waits");

        let (gone, answer) = channel::<bool>();
        gate.admit("close", vec![answer], now);
        drop(gone);
        assert_eq!(gate.poll(now, false), Some(Outcome::Go("close")));
    }

    #[test]
    fn a_question_on_the_screen_waits_for_the_user() {
        let now = Instant::now();
        let mut gate = LeaveGate::new();
        let (_page, answer) = channel::<bool>();
        gate.admit("close", vec![answer], now);
        assert_eq!(gate.poll(now + 60 * PATIENCE, true), None);
        assert_eq!(gate.poll(now + 60 * PATIENCE + PATIENCE / 2, false), None);
        assert_eq!(gate.poll(now + 61 * PATIENCE, false), Some(Outcome::Go("close")));
    }
}
