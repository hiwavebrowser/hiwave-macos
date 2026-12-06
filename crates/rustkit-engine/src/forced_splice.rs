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
/// kept tree built under other inputs is not spliced into.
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
        }
    }
}

/// Where a kept tree was built: the mutation log's epoch and length then, and the build inputs.
#[derive(Clone, Debug)]
pub(crate) struct At {
    epoch: u64,
    log_len: usize,
    key: Key,
}

/// The task's last forced build's tree, before layout (`ViewLayout::forced_unlaid`).
pub(crate) struct Kept {
    pub(crate) base: SpliceBase,
    pub(crate) at: At,
}

/// What a forced read splices: the elements to build (the dirty set's nodes since the kept
/// tree) and the tree to put them in.
pub(crate) struct Input {
    pub(crate) base: SpliceBase,
    pub(crate) roots: Vec<usize>,
}

/// Where the log stands now, for the tree this read builds to be kept at; `None` when it cannot
/// be kept (no log, or a log that overflowed).
pub(crate) fn at_now(writes: &ControlWrites, key: Key) -> Option<At> {
    let log = writes.mutation_log.as_ref()?.borrow();
    (!log.full).then(|| At { epoch: log.epoch, log_len: log.records.len(), key })
}

/// What this forced read can splice, or why it builds in full. Takes the kept tree either way:
/// the read's own build keeps the next one.
/// `control_writes`: the read carried control value or checkedness writes (drained before the
/// build, so told apart here).
pub(crate) fn plan(
    lay: &ViewLayout,
    document: &Document,
    writes: &ControlWrites,
    control_writes: bool,
    key: &Key,
) -> Result<Input, &'static str> {
    let kept = lay.forced_unlaid.borrow_mut().take();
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
    let Some(log) = writes.mutation_log.as_ref() else {
        return Err("no log");
    };
    let log = log.borrow();
    if log.full {
        return Err("log full");
    }
    if log.epoch != kept.at.epoch || log.records.len() < kept.at.log_len {
        return Err("log taken since");
    }
    if kept.at.key != *key {
        return Err("build inputs changed");
    }
    let since = MutationLog { records: log.records[kept.at.log_len..].to_vec(), full: false, epoch: log.epoch };
    drop(log);
    let index = lay.rule_reads.borrow();
    let dirty = DirtySet::compute(&since, document, index.as_deref().map(|ix| &ix.reads.invalidation));
    if let Some(why) = dirty.full {
        return Err(why);
    }
    // Nothing a build reads was written since: the kept tree is the answer, but a build that
    // builds nothing would end as if every element had gone (the animations' sweep). Built in
    // full; rare, since a read forces a build only after a write.
    if dirty.nodes.is_empty() {
        return Err("nothing written since");
    }
    let mut roots: Vec<usize> = dirty.nodes.keys().copied().collect();
    roots.sort_unstable();
    Ok(Input { base: kept.base, roots })
}

thread_local! {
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

/// This thread's forced reads so far: spliced, built in full by reason, and verify differences.
#[cfg(test)]
pub(crate) fn counts() -> (u64, BTreeMap<String, u64>, u64) {
    (SPLICED.with(Cell::get), MISSES.with(|m| m.borrow().clone()), DIFFERENCES.with(Cell::get))
}
