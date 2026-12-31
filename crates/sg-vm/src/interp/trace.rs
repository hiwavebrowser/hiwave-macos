//! The script frames under a call, for stack traces: the interpreter's, those of machine code, and what is between.

use super::{Frame, Functions, Loaded};
use crate::scope::Args;

/// What called the outermost frame of a run, for the traces taken in it.
///
/// The synchronous call borrows its parent `Args` for `'a`. The register window and parent trace outlive that borrow,
/// which ends on return. Each nested native call shortens the borrow to its own call window.
#[derive(Clone, Copy)]
pub(crate) enum Bridge<'a> {
    /// The host, or native code that does not say: a trace ends here.
    Unknown,
    /// A native method that a trace names, with its callers.
    Method(&'static str, &'a Args<'a>),
    /// A native function that a trace leaves out, as `Function.prototype.call`: it goes on with its callers.
    Through(&'a Args<'a>),
    /// Compiled code: a trace goes on with its frames.
    Compiled(&'a CompiledCall<'a>),
}

impl Bridge<'_> {
    /// How many script frames of compiled code and of its interpreter are under the run.
    pub(super) fn frames(&self) -> usize {
        match self {
            Bridge::Compiled(call) => call.frame.depth as usize + 1,
            _ => 0,
        }
    }
}

/// A call that compiled code makes through the VM: the frame that calls, and what is under the machine code.
pub(crate) struct CompiledCall<'a> {
    pub(super) frame: sg_jit::JitFrame<'a>,
    pub(super) functions: &'a Functions,
    /// The frames of the interpreter that entered the machine code.
    pub(super) callers: &'a [Frame<'a>],
    /// What called that interpreter.
    pub(super) bridge: Bridge<'a>,
}

/// Borrow the active run only for the duration of a direct native call.
pub(crate) struct Trace<'a> {
    pub(crate) bridge: Bridge<'a>,
    /// The interpreter's frame. `None` for a call that no frame of the interpreter makes: they all come from `bridge`.
    pub(super) current: Option<Frame<'a>>,
    pub(super) callers: &'a [Frame<'a>],
}

/// A script frame in a trace, at the instruction it is executing.
#[derive(Clone, Copy)]
pub(crate) struct Site<'a> {
    pub(crate) at: &'a Loaded,
    pub(crate) pc: u32,
    pub(crate) base: u32,
    pub(crate) construct: bool,
}

impl<'a> Site<'a> {
    fn of(frame: &Frame<'a>) -> Self {
        Site { at: frame.at, pc: frame.pc.saturating_sub(1), base: frame.base, construct: frame.construct }
    }

    /// `None` if the frame is at no instruction of its function, which would be a fault of the machine code.
    fn compiled(frame: &sg_jit::JitFrame<'_>, functions: &'a Functions) -> Option<Self> {
        let at = functions.get(frame.loaded_id);
        let site = Site { at, pc: frame.pc, base: frame.base, construct: frame.constructing };
        ((frame.pc as usize) < at.f.code.len()).then_some(site)
    }
}

impl<'a> Trace<'a> {
    /// The frames of this run of the interpreter only, the innermost first.
    pub(super) fn own(&self) -> impl Iterator<Item = Site<'a>> + '_ {
        self.current.iter().chain(self.callers.iter().rev()).map(Site::of)
    }

    /// Every script frame down to a named native method or the host, the innermost first.
    pub(crate) fn walk(&self) -> Walk<'a> {
        Walk { current: self.current.as_ref().map(Site::of), compiled: None, callers: self.callers, bridge: self.bridge }
    }
}

pub(crate) struct Walk<'a> {
    current: Option<Site<'a>>,
    compiled: Option<(sg_jit::JitFrame<'a>, &'a Functions)>,
    callers: &'a [Frame<'a>],
    bridge: Bridge<'a>,
}

impl<'a> Walk<'a> {
    /// The compiled frames of `call` and those of the interpreter that entered them.
    pub(super) fn of_run(call: &CompiledCall<'a>) -> Self {
        let compiled = Some((call.frame, call.functions));
        Walk { current: None, compiled, callers: call.callers, bridge: Bridge::Unknown }
    }

    /// The native method the walk ended at, and what it was called with.
    pub(crate) fn method(&self) -> Option<(&'static str, &'a Args<'a>)> {
        match self.bridge {
            Bridge::Method(name, args) => Some((name, args)),
            _ => None,
        }
    }
}

impl<'a> Iterator for Walk<'a> {
    type Item = Site<'a>;

    fn next(&mut self) -> Option<Site<'a>> {
        loop {
            if let Some(site) = self.current.take() {
                return Some(site);
            }
            if let Some((frame, functions)) = self.compiled.take() {
                let site = Site::compiled(&frame, functions);
                if site.is_some() {
                    self.compiled = frame.caller().map(|caller| (caller, functions));
                } else {
                    self.callers = &[];
                    self.bridge = Bridge::Unknown;
                }
                return site;
            }
            if let Some((last, rest)) = self.callers.split_last() {
                self.callers = rest;
                return Some(Site::of(last));
            }
            match self.bridge {
                Bridge::Compiled(call) => {
                    self.compiled = Some((call.frame, call.functions));
                    (self.callers, self.bridge) = (call.callers, call.bridge);
                }
                Bridge::Through(args) => *self = args.trace()?.walk(),
                Bridge::Unknown | Bridge::Method(..) => return None,
            }
        }
    }
}
