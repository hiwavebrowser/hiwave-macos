//! FORCED-SPLICE (REBUILD-SUBTREE-LAYOUT, part 1): a geometry read forced after a write builds
//! only the elements written since the task's previous forced build and splices them into the
//! tree that build kept, instead of building the whole document again (cnn.com: 230 reads, each
//! a whole-page build of 2,354 elements after a one-headline `innerText` write).
//!
//! `RUSTKIT_FORCED_SPLICE`: `on` (default), `off` (every forced read builds in full, as before),
//! or `verify` (splice, then build in full beside it, compare the two box trees, count and log
//! the first difference, and answer from the full build; under `cfg(test)` a difference panics).

use crate::layout_ctx::{BuildView, ViewLayout};
use crate::restyle_invalidation::DirtySet;
use rustkit_bindings::{ControlWrites, MutationLog};
use rustkit_dom::Document;
use rustkit_layout::LayoutBox;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Off,
    On,
    Verify,
}

pub(crate) fn mode_from(value: Option<&str>) -> Mode {
    match value {
        Some("off") | Some("0") => Mode::Off,
        Some("verify") => Mode::Verify,
        _ => Mode::On,
    }
}

thread_local! {
    static TEST_MODE: Cell<Option<Mode>> = const { Cell::new(None) };
}

pub(crate) fn mode() -> Mode {
    if let Some(mode) = TEST_MODE.with(Cell::get) {
        return mode;
    }
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| mode_from(std::env::var("RUSTKIT_FORCED_SPLICE").ok().as_deref()))
}

/// Run the current thread's forced reads under `mode` (tests); `None` goes back to the
/// environment's.
#[cfg(test)]
pub(crate) fn set_mode_for_test(mode: Option<Mode>) {
    TEST_MODE.with(|m| m.set(mode));
}

/// A kept box tree to splice into, and what was true when it was built that a splice must find
/// unchanged (`LayoutCtx::spliced_build`'s refusals).
pub(crate) struct SpliceBase {
    pub(crate) tree: LayoutBox,
    /// A transition or animation was moving when it was built.
    pub(crate) animated: bool,
    /// The script animation layer's generation then.
    pub(crate) generation: u64,
    /// The image cache's generation then.
    pub(crate) images: u64,
}

/// What a build reads besides the DOM and the animation and image state `SpliceBase` holds: a
/// kept tree built under other inputs is not spliced into or answered from.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Key {
    bounds: (u32, u32),
    focus: Option<usize>,
    dpr: u32,
    /// The `<link>` sheets the build was handed (their list, by address).
    sheets: usize,
    /// The web font generation (`rustkit_layout::webfonts::generation`): text metrics.
    fonts: u64,
    /// The view's control edit and checked state (`retained_controls_fingerprint`).
    controls: u64,
    /// Element scroll offsets (`ElementScrolls::generation`): a laid-out tree carries them.
    scrolls: u64,
}

impl Key {
    pub(crate) fn of(lay: &ViewLayout, build: &BuildView, bounds: (u32, u32)) -> Key {
        Key {
            bounds,
            focus: build.focus.map(|n| n.raw()),
            dpr: build.dpr.to_bits(),
            sheets: std::rc::Rc::as_ptr(&build.external_sheets) as *const () as usize,
            fonts: rustkit_layout::webfonts::generation(),
            controls: crate::retained_controls_fingerprint(lay),
            scrolls: lay.element_scrolls.borrow().generation,
        }
    }
}

/// When a kept tree was built: the mutation log's epoch then (a log taken since is another
/// task's), and the build inputs.
#[derive(Clone, Debug)]
pub(crate) struct At {
    epoch: u64,
    key: Key,
}

/// The task's last forced build (`ViewLayout::forced_unlaid`): its tree before layout, to splice
/// into, and as laid out, to answer a read after writes that changed nothing a build reads.
pub(crate) struct Kept {
    pub(crate) base: SpliceBase,
    pub(crate) laid: Rc<LayoutBox>,
    pub(crate) max_scroll: (f32, f32),
    pub(crate) at: At,
}

/// What a forced read splices: the elements to build (the dirty set's nodes since the last
/// forced read) and the tree to put them in. `unchanged`: none (verify mode builds in full beside
/// the kept tree and compares).
pub(crate) struct Input {
    pub(crate) base: SpliceBase,
    pub(crate) roots: Vec<usize>,
    pub(crate) unchanged: bool,
}

/// A forced read's plan.
pub(crate) enum Plan {
    /// Build `Input::roots` into the kept tree.
    Splice(Input),
    /// Nothing a build reads changed since the kept tree: answer from it as laid out.
    Unchanged(Kept),
}

/// Where the log stands now, for the tree this read builds to be kept at; `None` without a log.
pub(crate) fn at_now(writes: &ControlWrites, key: Key) -> Option<At> {
    let log = writes.mutation_log.as_ref()?.borrow();
    Some(At { epoch: log.epoch, key })
}

/// What this forced read can do instead of a full build, or why it builds in full. Takes the
/// records since the last forced read and the kept tree either way: the read's own build keeps
/// the next ones.
///
/// `control_writes`: the read carried control value or checkedness writes (drained before the
/// build, so told apart here).
pub(crate) fn plan(
    lay: &ViewLayout,
    document: &Document,
    writes: &ControlWrites,
    control_writes: bool,
    key: &Key,
) -> Result<Plan, &'static str> {
    let kept = lay.forced_unlaid.borrow_mut().take();
    let since = writes.mutation_log.as_ref().map(|log| {
        let mut log = log.borrow_mut();
        let epoch = log.epoch;
        (log.take_since_forced(), epoch)
    });
    if mode() == Mode::Off {
        return Err("off");
    }
    let Some(kept) = kept else {
        return Err("no kept tree");
    };
    // A mark with no log record: what changed is more than the log says (#1669: never trust a
    // partial dirty set).
    if writes.unlogged {
        return Err("unlogged mark");
    }
    if control_writes {
        return Err("control write");
    }
    let Some(((records, overflowed), epoch)) = since else {
        return Err("no log");
    };
    if overflowed {
        return Err("log full");
    }
    if epoch != kept.at.epoch {
        return Err("log taken since");
    }
    if kept.at.key != *key {
        return Err("build inputs changed");
    }
    let since = MutationLog { records, full: false, epoch, ..MutationLog::default() };
    let index = lay.rule_reads.borrow();
    let dirty = DirtySet::compute(&since, document, index.as_deref().map(|ix| &ix.reads.invalidation));
    drop(index);
    if let Some(why) = dirty.full {
        return Err(why);
    }
    // Nothing a build reads was written since: the kept tree is what a build would build.
    if dirty.nodes.is_empty() {
        if mode() == Mode::Verify {
            return Ok(Plan::Splice(Input { base: kept.base, roots: Vec::new(), unchanged: true }));
        }
        return Ok(Plan::Unchanged(kept));
    }
    let mut roots: Vec<usize> = dirty.nodes.keys().copied().collect();
    roots.sort_unstable();
    Ok(Plan::Splice(Input { base: kept.base, roots, unchanged: false }))
}

thread_local! {
    static UNCHANGED: Cell<u64> = const { Cell::new(0) };
    static SPLICED: Cell<u64> = const { Cell::new(0) };
    static MISSES: RefCell<BTreeMap<String, u64>> = const { RefCell::new(BTreeMap::new()) };
    static DIFFERENCES: Cell<u64> = const { Cell::new(0) };
    static LAST: RefCell<String> = const { RefCell::new(String::new()) };
}

/// A forced read that built in full, and why.
pub(crate) fn note_miss(why: &str) {
    MISSES.with(|m| *m.borrow_mut().entry(why.to_string()).or_insert(0) += 1);
    LAST.with(|l| *l.borrow_mut() = format!("miss:{why}"));
}

/// What a planned splice came to in the build: `None` spliced, `Some(why)` the splice refused.
pub(crate) fn note_outcome(refused: Option<String>) {
    match refused {
        None => {
            SPLICED.with(|c| c.set(c.get() + 1));
            LAST.with(|l| *l.borrow_mut() = "spliced".to_string());
        }
        Some(why) => note_miss(&why),
    }
}

/// A forced read answered from the kept tree: nothing a build reads was written since.
pub(crate) fn note_unchanged() {
    UNCHANGED.with(|c| c.set(c.get() + 1));
    LAST.with(|l| *l.borrow_mut() = "unchanged".to_string());
}

/// Verify mode: the splice differs from the full build beside it.
pub(crate) fn note_difference(difference: &str) {
    DIFFERENCES.with(|c| c.set(c.get() + 1));
    tracing::error!(%difference, "Forced splice differs from a full build");
    #[cfg(test)]
    panic!("forced splice differs from a full build: {difference}");
}

/// The last forced read's outcome, for its log line (`spliced` or `miss:<why>`).
pub(crate) fn last_outcome() -> String {
    LAST.with(|l| l.borrow().clone())
}

/// This thread's forced reads so far: spliced, unchanged, built in full by reason, and verify
/// differences.
#[cfg(test)]
pub(crate) fn counts() -> (u64, u64, BTreeMap<String, u64>, u64) {
    (
        SPLICED.with(Cell::get),
        UNCHANGED.with(Cell::get),
        MISSES.with(|m| m.borrow().clone()),
        DIFFERENCES.with(Cell::get),
    )
}
