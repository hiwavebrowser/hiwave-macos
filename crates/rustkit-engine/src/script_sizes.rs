//! How much script a page may run, in bytes of source: a limit for one script, and one for a page's large scripts
//! together, its frames' included. The parse and compile of a script peak at about 85 bytes of memory per source byte.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use rustkit_bindings::DomBindings;

use crate::{inspector::Inspector, inspector_glue, ScriptOutcome};

/// The limits on the size of a page's scripts ([`crate::EngineConfig::script_size_limits`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptSizeLimits {
    /// The largest script that is run.
    pub script: usize,
    /// What the page's large scripts may have together.
    pub page: usize,
    /// A script over this is a large one: only those count for `page`, so a page that goes on loading small ones
    /// is never held to it.
    pub large: usize,
}

impl Default for ScriptSizeLimits {
    fn default() -> Self {
        // 24 MiB: a peak of about 2.1 GB.
        Self { script: 24 << 20, page: 48 << 20, large: 4 << 20 }
    }
}

const SCRIPT_TOO_LARGE: &str = "too large to run inside the script budget";
const PAGE_TOO_LARGE: &str = "too large with the page's other large scripts";

/// The large scripts one document has run. A page and its frames share the sum; a document that goes away takes its
/// part out.
pub(crate) struct ScriptSizes {
    limits: ScriptSizeLimits,
    page: Rc<Cell<usize>>,
    own: Cell<usize>,
    /// For a frame: its page's Inspector, which has the console a person reads.
    page_inspector: Option<Arc<Inspector>>,
}

impl Drop for ScriptSizes {
    fn drop(&mut self) {
        self.page.set(self.page.get() - self.own.get());
    }
}

impl ScriptSizes {
    pub(crate) fn new(limits: ScriptSizeLimits) -> Self {
        Self { limits, page: Rc::default(), own: Cell::new(0), page_inspector: None }
    }

    /// For the document of a frame in this one, whose view has `inspector`.
    pub(crate) fn for_frame(&self, inspector: &Arc<Inspector>) -> Self {
        Self {
            limits: self.limits,
            page: self.page.clone(),
            own: Cell::new(0),
            page_inspector: Some(self.page_inspector.as_ref().unwrap_or(inspector).clone()),
        }
    }

    /// For the next document of the same view.
    pub(crate) fn for_next_document(&self) -> Self {
        match &self.page_inspector {
            Some(inspector) => self.for_frame(inspector),
            None => Self::new(self.limits),
        }
    }

    /// Whether a script of `bytes` may start, which then counts. One that may not is reported, in the log and on the
    /// page's console, by its `place` (its URL or `inline#n`).
    pub(crate) fn admit(
        &self,
        bytes: usize,
        place: &str,
        bindings: &DomBindings,
        inspector: &Inspector,
    ) -> Result<(), ScriptOutcome> {
        let (limits, page) = (self.limits, self.page.get());
        let large = bytes > limits.large;
        let place = || crate::console_log::brief_place(place);
        let (why, note) = if bytes > limits.script {
            (SCRIPT_TOO_LARGE, format!("Script not run: {} has {bytes} bytes, and a script may have {}", place(), limits.script))
        } else if large && page.saturating_add(bytes) > limits.page {
            let note = format!(
                "Script not run: {} has {bytes} bytes, and a page's large scripts may have {} together, of which {page} have run",
                place(),
                limits.page
            );
            (PAGE_TOO_LARGE, note)
        } else {
            if large {
                self.page.set(page + bytes);
                self.own.set(self.own.get() + bytes);
            }
            return Ok(());
        };
        tracing::warn!("{note}");
        inspector_glue::console_error(bindings, self.page_inspector.as_deref().unwrap_or(inspector), &note);
        Err(ScriptOutcome::Skipped(why))
    }
}
