//! Engine-agnostic thread-local diagnostic state, native stack budgets, interrupt attribution, and execution deadlines.
use crate::control;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

thread_local! {
    static DIAG_TURN: Cell<&'static str> = const { Cell::new("") };
    static DIAG_JOB: Cell<&'static str> = const { Cell::new("") };
    static DIAG_NAV: Cell<u64> = const { Cell::new(0) };
    pub(crate) static DIAG_CONTROL: RefCell<Option<Arc<control::ViewControl>>> = const { RefCell::new(None) };
    pub(crate) static DIAG_STAMP: RefCell<Option<Arc<control::ThreadStamp>>> = const { RefCell::new(None) };
    static DEADLINE_TRIP_US: Cell<u64> = const { Cell::new(0) };
    /// SYNC-XHR: microseconds this thread has spent inside script waiting outside it (a
    /// synchronous request's network wait), ever; see [`outside_script_us`].
    pub(crate) static OUTSIDE_SCRIPT_US: Cell<u64> = const { Cell::new(0) };
    pub(crate) static NATIVE_STACK_BUDGET: Cell<Option<usize>> = const { Cell::new(None) };
    static REENTRY_ORIGIN: Cell<usize> = const { Cell::new(0) };
}

static REENTRY_USED: AtomicUsize = AtomicUsize::new(0);

/// The kind of turn whose script is running: `load`, `live`, `navigation-teardown`.
/// Empty when no turn has been marked. Restored when the guard drops.
pub fn set_diag_turn(turn: &'static str) {
    DIAG_TURN.with(|cell| cell.set(turn));
}

pub fn diag_turn() -> &'static str {
    DIAG_TURN.with(Cell::get)
}

/// The job inside the turn: `timer`, `microtask`, or empty.
pub fn set_diag_job(job: &'static str) {
    DIAG_JOB.with(|cell| cell.set(job));
}

pub fn diag_job() -> &'static str {
    DIAG_JOB.with(Cell::get)
}

/// Navigation id of the document the window thread is loading or showing.
pub fn set_diag_nav(nav: u64) {
    DIAG_NAV.with(|cell| cell.set(nav));
}

pub fn diag_nav() -> u64 {
    DIAG_NAV.with(Cell::get)
}

/// SYNC-XHR: microseconds this thread has spent, while running script, waiting outside it (a
/// synchronous request's network wait), counted since the thread started. An embedder that
/// charges script time reads it before and after an execution and leaves the difference out.
pub fn outside_script_us() -> u64 {
    OUTSIDE_SCRIPT_US.with(Cell::get)
}

pub(crate) fn note_deadline_trip() {
    DEADLINE_TRIP_US.with(|at| at.set(control::mono_us()));
}

pub(crate) fn clear_deadline_trip() {
    DEADLINE_TRIP_US.with(|at| at.set(0));
}

/// `word=… turn_id=… setter=… setter_target=… setter_age_us=… wall_us=… turn_budget_us=… deadline_age_us=… depth=… host_depth=… recursion_limit=… host_limit=… max_depth=…`
/// for an interrupt log. Empty clocks read as `-` or zero when nothing is armed.
/// `depth` is the JavaScript frame count at the last recursion check, and
/// `recursion_limit` is the frame cap that check used.
pub fn interrupt_attribution() -> String {
    let (word, setter, setter_at, setter_target) = DIAG_CONTROL.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|control| control.word_writer())
            .unwrap_or((0, "-", 0, 0))
    });
    let (turn, wall, turn_budget) = DIAG_STAMP.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|stamp| stamp.timing())
            .unwrap_or((0, 0, 0))
    });
    let now = control::mono_us();
    let setter_age = if setter_at == 0 {
        0
    } else {
        now.saturating_sub(setter_at)
    };
    let deadline_age = DEADLINE_TRIP_US.with(|at| {
        let tripped = at.get();
        if tripped == 0 {
            None
        } else {
            Some(now.saturating_sub(tripped))
        }
    });
    let target = if setter_target == control::ALL {
        "all".to_string()
    } else {
        setter_target.to_string()
    };
    let deadline = deadline_age
        .map(|age| age.to_string())
        .unwrap_or_else(|| "-".to_string());
    let depth = "depth=- host_depth=- recursion_limit=- host_limit=- max_depth=-".to_string();
    format!(
        "word={word} turn_id={turn} setter={setter} setter_target={target} setter_age_us={setter_age} wall_us={wall} turn_budget_us={turn_budget} deadline_age_us={deadline} {depth}"
    )
}

/// Sets [`diag_turn`] and puts the previous kind back on drop.
pub struct DiagTurn {
    prev: &'static str,
}

impl DiagTurn {
    pub fn enter(turn: &'static str) -> Self {
        let prev = diag_turn();
        set_diag_turn(turn);
        Self { prev }
    }
}

impl Drop for DiagTurn {
    fn drop(&mut self) {
        set_diag_turn(self.prev);
    }
}

/// Sets [`diag_job`] and puts the previous job back on drop.
pub struct DiagJob {
    prev: &'static str,
}

impl DiagJob {
    pub fn enter(job: &'static str) -> Self {
        let prev = diag_job();
        set_diag_job(job);
        Self { prev }
    }
}

impl Drop for DiagJob {
    fn drop(&mut self) {
        set_diag_job(self.prev);
    }
}

/// The budget of a thread that sets none.
const DEFAULT_NATIVE_STACK_BUDGET: usize = 1 << 20;

/// The native stack budget for a thread with `stack` bytes of it: half. Text that a script compiles gets what is left of
/// the budget, and the passes over its tree may use as much again (`Vm::compile_text`), so a budget is never more than half.
pub const fn native_stack_budget_for(stack: usize) -> usize {
    stack / 2
}

// The threads this crate knows: Rust's own default of 2 MiB, and a page script's.
const _: () = assert!(2 * DEFAULT_NATIVE_STACK_BUDGET <= 2 << 20);
const _: () = assert!(2 * native_stack_budget_for(crate::SCRIPT_THREAD_STACK_SIZE) <= crate::SCRIPT_THREAD_STACK_SIZE);

/// Tell runtimes made on this thread how much native stack a script turn may use before a
/// built-in that recurses in Rust (JSON.stringify of nested arrays, `flat`, a Proxy chain, the
/// parser) throws a `RangeError` instead of overflowing the thread. Call it first thing on a
/// thread whose stack size you chose, with [`native_stack_budget_for`] that size. A
/// thread that never calls it gets the engine's 1 MiB default, which fits any 2 MiB thread.
pub fn set_thread_native_stack_budget(bytes: Option<usize>) {
    NATIVE_STACK_BUDGET.with(|budget| budget.set(bytes));
}

/// Active thread's native stack budget (defaults to 1 MiB to fit standard 2 MiB threads).
pub(crate) fn native_stack_budget() -> usize {
    NATIVE_STACK_BUDGET.with(|budget| budget.get().unwrap_or(DEFAULT_NATIVE_STACK_BUDGET))
}

/// Native-stack bytes the re-entry probe has climbed on this process.
/// Zero until a test installs the probe and runs it.
pub fn reentry_stack_used() -> usize {
    REENTRY_USED.load(Ordering::Relaxed)
}

/// Record the current stack address during a `__rk_reenter` climb.
pub(crate) fn record_reentry_stack(reset_origin: bool) {
    let marker = 0u8;
    let sp = (&marker as *const u8) as usize;
    REENTRY_ORIGIN.with(|origin| {
        if reset_origin || origin.get() == 0 {
            origin.set(sp);
        }
        let used = origin.get().abs_diff(sp);
        REENTRY_USED.fetch_max(used, Ordering::Relaxed);
    });
}

/// A wall-clock time after which the host stops answering script (see
/// [`crate::JsRuntime::set_execution_deadline`]), and whether that has happened.
#[derive(Default)]
pub(crate) struct ExecutionDeadline {
    pub(crate) at: Cell<Option<Instant>>,
    pub(crate) hit: Cell<bool>,
    /// How long after `at` the first refused host call came.
    pub(crate) late: Cell<Option<Duration>>,
    /// The view's interrupt word ([`crate::JsRuntime::set_view_control`]), which
    /// another thread may set. The engine reads it itself, at every call
    /// (host calls included) and loop back-edge; this copy says whether it
    /// was what stopped the script.
    pub(crate) control: RefCell<Option<Arc<control::ViewControl>>>,
    /// The turn running now ([`crate::JsRuntime::begin_turn`]); 0 = none.
    pub(crate) turn: Cell<u64>,
    /// Whether the engine compares the word with `turn` now: not during
    /// bookkeeping ([`crate::JsRuntime::evaluate_bookkeeping`]).
    pub(crate) armed: Cell<bool>,
    /// The stamp the open turn is on, for the grace turn after a stop.
    pub(crate) stamp: RefCell<Option<Arc<control::ThreadStamp>>>,
    /// Whether this turn's grace turn has been opened.
    pub(crate) graced: Cell<bool>,
}

impl ExecutionDeadline {
    /// Whether the view's interrupt word stops the running turn.
    pub(crate) fn interrupted(&self) -> bool {
        self.control
            .borrow()
            .as_ref()
            .is_some_and(|control| control.stops(self.turn.get()))
    }
}

/// A limit of the engine's own that ended a script or a drain of jobs. The page cannot catch either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineLimit {
    /// The loop-iteration limit.
    Loop,
    /// The cap on the jobs of one drain.
    Jobs,
}

pub(crate) const STOPPED: &str = "Script execution interrupted";
const LOOP_LIMIT: &str = "RuntimeLimitError: Loop iteration limit exceeded";
const JOB_LIMIT: (&str, &str) = ("Job queue iteration limit (", ") exceeded");

pub(crate) fn job_limit_text(limit: u64) -> String {
    format!("{}{limit}{}", JOB_LIMIT.0, JOB_LIMIT.1)
}

/// The limit an error text of this crate's names. What a page throws never reads as one: see [`page_text`].
pub fn engine_limit(message: &str) -> Option<EngineLimit> {
    if message == LOOP_LIMIT {
        return Some(EngineLimit::Loop);
    }
    let count = message.strip_prefix(JOB_LIMIT.0)?.strip_suffix(JOB_LIMIT.1)?;
    count.parse::<u64>().is_ok().then_some(EngineLimit::Jobs)
}

/// The text of something the page threw, told apart from the engine's own.
pub(crate) fn page_text(text: String) -> String {
    match engine_limit(&text) {
        Some(_) => format!("Uncaught {text}"),
        None => text,
    }
}

/// Why the engine stopped a script: the embedder's deadline or interrupt, or else the loop-iteration limit.
pub(crate) fn stopped_text(deadline: &ExecutionDeadline) -> String {
    stop_text(stopped_by_embedder(deadline)).to_owned()
}

/// Whether what stopped a script now was the embedder, which is noted.
pub(crate) fn stopped_by_embedder(deadline: &ExecutionDeadline) -> bool {
    let stopped = deadline.hit.get() || deadline.interrupted();
    if stopped {
        deadline.hit.set(true);
        note_deadline_trip();
    }
    stopped
}

pub(crate) fn stop_text(by_embedder: bool) -> &'static str {
    if by_embedder { STOPPED } else { LOOP_LIMIT }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_engine_s_own_texts_are_limits() {
        assert_eq!(engine_limit(LOOP_LIMIT), Some(EngineLimit::Loop));
        assert_eq!(engine_limit(&job_limit_text(100_000)), Some(EngineLimit::Jobs));
        for page in [LOOP_LIMIT.to_owned(), job_limit_text(5)] {
            assert_eq!(engine_limit(&page_text(page.clone())), None, "{page}");
            assert_eq!(engine_limit(&format!("{page} ")), None, "{page}");
        }
        assert_eq!(engine_limit("Job queue iteration limit (many) exceeded"), None);
        assert_eq!(page_text("TypeError: x".to_owned()), "TypeError: x");
    }
}
