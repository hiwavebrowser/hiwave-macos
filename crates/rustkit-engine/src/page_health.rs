//! Whether a content thread's page still moves (PAGE-RECOVERY).
//!
//! The page thread notes each turn and each command it takes ([`Progress::moved`]) and when it
//! sleeps ([`Progress::idle`]). A page is hung when it is awake and has noted nothing for longer
//! than [`hang_limit`]: script has its own budgets (5 to 30 s), so what lasts longer is native
//! code that will not end.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Why a page's thread is no use any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageFailure {
    /// It panicked.
    Crashed,
    /// It has not finished one piece of work for longer than any budget.
    Hung,
}

/// Longer than every script budget and the 30 s limit of a synchronous request.
const HANG_LIMIT: Duration = Duration::from_secs(60);

/// [`HANG_LIMIT`], or `HIWAVE_PAGE_HANG_MS` (tests; a stress run whose own turn budget is longer).
pub(crate) fn hang_limit() -> Duration {
    static LIMIT: OnceLock<Duration> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        let ms = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok()).map(Duration::from_millis);
        ms("HIWAVE_PAGE_HANG_MS").unwrap_or_else(|| {
            HANG_LIMIT.max(ms("HIWAVE_STRESS_TURN_BUDGET_MS").unwrap_or_default() + Duration::from_secs(30))
        })
    })
}

#[cfg(not(test))]
fn process_start() -> Instant {
    Instant::now()
}

/// Tests run in a process that is already older than [`HANG_LIMIT`].
#[cfg(test)]
fn process_start() -> Instant {
    Instant::now().checked_sub(HANG_LIMIT * 2).expect("the machine has been up for two minutes")
}

fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(process_start).elapsed().as_millis() as u64
}

#[derive(Debug)]
pub(crate) struct Progress {
    at: AtomicU64,
    idle: AtomicBool,
}

/// A page is as old as its record: a new thread has not been stuck since the process began.
impl Default for Progress {
    fn default() -> Self {
        Self { at: AtomicU64::new(now_ms()), idle: AtomicBool::new(false) }
    }
}

impl Progress {
    /// The page took a turn or a command.
    pub(crate) fn moved(&self) {
        self.at.store(now_ms(), Ordering::Release);
    }

    /// The page thread goes to sleep, or wakes.
    pub(crate) fn idle(&self, idle: bool) {
        self.moved();
        self.idle.store(idle, Ordering::Release);
    }

    /// As if what the page last noted were `by` older.
    #[cfg(test)]
    pub(crate) fn age(&self, by: Duration) {
        self.at.fetch_sub(by.as_millis() as u64, Ordering::AcqRel);
    }

    /// The page waits for the person (a dialog) until the answer is dropped.
    pub(crate) fn wait(&self) -> Waiting<'_> {
        self.idle(true);
        Waiting(self)
    }

    /// How long the page has been in one piece of work; zero while it sleeps.
    pub(crate) fn stuck_for(&self) -> Duration {
        if self.idle.load(Ordering::Acquire) {
            return Duration::ZERO;
        }
        Duration::from_millis(now_ms().saturating_sub(self.at.load(Ordering::Acquire)))
    }
}

pub(crate) struct Waiting<'a>(&'a Progress);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.idle(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_page_is_not_stuck_however_old_the_process_is() {
        assert!(now_ms() >= HANG_LIMIT.as_millis() as u64);
        assert!(Progress::default().stuck_for() < Duration::from_secs(1));
    }

    #[test]
    fn only_an_awake_page_is_stuck() {
        let page = Progress::default();
        page.moved();
        std::thread::sleep(Duration::from_millis(30));
        assert!(page.stuck_for() >= Duration::from_millis(30));
        {
            let _dialog = page.wait();
            std::thread::sleep(Duration::from_millis(30));
            assert_eq!(page.stuck_for(), Duration::ZERO);
        }
        assert!(page.stuck_for() < Duration::from_millis(25), "the wait does not count once it ends");
    }
}
