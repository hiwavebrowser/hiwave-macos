//! How much script a page may run, in bytes of source: a limit for one script, and one for a page's large scripts
//! together, its frames' included. The parse and compile of a script peak at about 85 bytes of memory per source byte.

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
