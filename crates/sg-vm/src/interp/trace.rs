//! What a run is called by, and a script frame as a walk over the calls under way shows it (see `origin.rs`).

/// What called the outermost frame of a run.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bridge {
    /// An instruction of the interpreter, native code, or the host.
    Unknown,
    /// A native method that a stack names: to `Function.prototype.caller` it is one.
    Method,
    /// Compiled code. There are this many script frames of it and of what is under it.
    Compiled(u32),
}

impl Bridge {
    /// How many script frames of compiled code and of its interpreter are under the run.
    pub(super) fn frames(self) -> usize {
        match self {
            Bridge::Compiled(frames) => frames as usize,
            _ => 0,
        }
    }
}

/// A script frame: a function by its number, at the instruction it is executing.
#[derive(Clone, Copy)]
pub(crate) struct Site {
    pub(crate) id: u32,
    pub(crate) pc: u32,
    pub(crate) base: u32,
    pub(crate) construct: bool,
}

/// One of the calls under way.
pub(crate) enum Step {
    Script(Site),
    /// A native method that called what came before.
    Method(&'static str),
}
