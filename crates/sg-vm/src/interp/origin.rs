//! Script provenance (`ScriptOrigin`) and throw-site tracking (`ThrowSite`) for HTML error and
//! `unhandledrejection` reporting (`P0-3`).

use super::{Loaded, Trace, Vm};
use crate::store::{Store, Word};
use std::cell::RefCell;
use std::rc::Rc;

/// Provenance attached to a loaded script/module and inherited by nested functions compiled within it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptOrigin {
    /// Registered script name (empty for anonymous/host code).
    pub name: Rc<str>,
    /// `Some(true)` = muted/unknown page script, `Some(false)` = same-origin page script, `None` = host code.
    pub withheld: Option<bool>,
}

impl Default for ScriptOrigin {
    fn default() -> Self {
        ScriptOrigin { name: Rc::from(""), withheld: None }
    }
}

/// Source location and script provenance recorded when an exception is thrown or queried at a call site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThrowSite {
    pub origin: ScriptOrigin,
    pub line: u32,
    pub column: u32,
}

/// One script frame captured at throw time for diagnostic reports and error stack formatting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThrowFrame {
    pub origin: ScriptOrigin,
    pub function: String,
    pub line: u32,
    pub column: u32,
}

#[derive(Clone, Copy)]
pub(crate) struct ActiveCall {
    pub(crate) base: u32,
    pub(crate) code: u32,
    pub(crate) argc: u32,
    /// Where the caller goes on, when that is the call before this one; or [`ActiveCall::NOWHERE`].
    from: u32,
}

impl ActiveCall {
    pub(crate) const NATIVE: u32 = u32::MAX;
    const NOWHERE: u32 = u32::MAX;
}

enum OriginEntry {
    /// `calls`: how many of [`OriginState::active_calls`] there were, the last being this function's; 0 when its
    /// callers have entries of their own.
    Jit { loaded_id: u32, pc: u32, calls: u32 },
    Origin { origin: ScriptOrigin },
    Trace { immediate: ScriptOrigin, page_site: Option<ThrowSite>, frames: Vec<ThrowFrame> },
}

#[derive(Default)]
pub(crate) struct OriginState {
    last_throw: RefCell<Option<ThrowSite>>,
    last_throw_frames: RefCell<Vec<ThrowFrame>>,
    entries: RefCell<Vec<OriginEntry>>,
    active_calls: RefCell<Vec<ActiveCall>>,
}

/// RAII guard restoring [`OriginState::active_calls`] on return or unwind.
pub(crate) struct CallStackGuard<'a> {
    state: &'a OriginState,
    saved: usize,
}

impl Drop for CallStackGuard<'_> {
    fn drop(&mut self) {
        self.state.active_calls.borrow_mut().truncate(self.saved);
    }
}

/// RAII guard popping the pushed [`OriginEntry`] on return or unwind (zero heap cloning on hot JIT paths).
pub(crate) struct OriginGuard<'a> {
    state: &'a OriginState,
}

impl Drop for OriginGuard<'_> {
    #[inline]
    fn drop(&mut self) {
        self.state.entries.borrow_mut().pop();
    }
}

impl OriginState {
    pub(crate) fn enter_trace(&self, trace: Option<&Trace<'_>>) -> Option<OriginGuard<'_>> {
        let trace = trace?;
        let immediate = trace.current.at.origin.clone();
        let mut page_site = None;
        let mut captured = Vec::new();
        let mut depth = 0;
        while let Some((at, pc)) = trace.origin_frame(depth) {
            let pos = at.f.position(pc as usize);
            let line = pos.map_or(0, |p| p.line);
            let column = pos.map_or(0, |p| p.column);
            if page_site.is_none() && at.origin.withheld.is_some() {
                page_site = Some(ThrowSite { origin: at.origin.clone(), line, column });
            }
            if captured.len() < 64 {
                captured.push(ThrowFrame {
                    origin: at.origin.clone(),
                    function: at.f.name.clone(),
                    line,
                    column,
                });
            }
            depth += 1;
        }
        self.entries.borrow_mut().push(OriginEntry::Trace { immediate, page_site, frames: captured });
        Some(OriginGuard { state: self })
    }

    pub(crate) fn enter_origin(&self, origin: ScriptOrigin) -> OriginGuard<'_> {
        self.entries.borrow_mut().push(OriginEntry::Origin { origin });
        OriginGuard { state: self }
    }

    /// Pushes the active JIT frame's `(loaded_id, pc)` with zero allocations; source position and
    /// `ThrowFrame` materialization happen lazily only if an error or stack trace is inspected.
    #[inline]
    pub(crate) fn enter_jit_frame(&self, loaded_id: u32, pc: u32) -> OriginGuard<'_> {
        self.entries.borrow_mut().push(OriginEntry::Jit { loaded_id, pc, calls: 0 });
        OriginGuard { state: self }
    }

    /// As [`OriginState::enter_jit_frame`], for a function the interpreter runs.
    pub(crate) fn enter_interpreted(&self, loaded_id: u32, pc: u32) -> OriginGuard<'_> {
        let calls = self.active_calls.borrow().len() as u32;
        self.entries.borrow_mut().push(OriginEntry::Jit { loaded_id, pc, calls });
        OriginGuard { state: self }
    }

    /// Goes through the functions of an [`OriginEntry::Jit`], innermost first, until `stop` says so.
    fn walk(&self, loaded_id: u32, pc: u32, calls: u32, mut stop: impl FnMut(u32, u32) -> bool) {
        if stop(loaded_id, pc) {
            return;
        }
        let list = self.active_calls.borrow();
        let mut at = calls as usize;
        while let (Some(call), Some(caller)) = (at.checked_sub(1).and_then(|i| list.get(i)), at.checked_sub(2).and_then(|i| list.get(i))) {
            if call.from == ActiveCall::NOWHERE || stop(caller.code, call.from.saturating_sub(1)) {
                return;
            }
            at -= 1;
        }
    }

    pub(crate) fn clear_throw(&self) {
        *self.last_throw.borrow_mut() = None;
        self.last_throw_frames.borrow_mut().clear();
    }

    fn collect_active_frames<S: Store>(&self, vm: &Vm<S>, out: &mut Vec<ThrowFrame>, limit: usize) {
        for entry in self.entries.borrow().iter().rev() {
            if out.len() >= limit {
                break;
            }
            match entry {
                OriginEntry::Jit { loaded_id, pc, calls } => self.walk(*loaded_id, *pc, *calls, |id, pc| {
                    let at = vm.loaded(id);
                    let pos = at.f.position(pc as usize);
                    out.push(ThrowFrame {
                        origin: at.origin.clone(),
                        function: at.f.name.clone(),
                        line: pos.map_or(0, |p| p.line),
                        column: pos.map_or(0, |p| p.column),
                    });
                    out.len() >= limit
                }),
                OriginEntry::Trace { frames, .. } => {
                    let room = limit - out.len();
                    out.extend(frames.iter().take(room).cloned());
                }
                OriginEntry::Origin { .. } => break,
            }
        }
    }

    pub(super) fn record_throw_in<S: Store>(&self, vm: &Vm<S>, at: &Loaded, pc: u32, frames: &[super::Frame<'_>]) {
        let mut slot = self.last_throw.borrow_mut();
        if slot.is_some() {
            return;
        }
        let mut stack = Vec::with_capacity(1 + frames.len());
        let top_pos = at.f.position(pc as usize);
        stack.push(ThrowFrame {
            origin: at.origin.clone(),
            function: at.f.name.clone(),
            line: top_pos.map_or(0, |p| p.line),
            column: top_pos.map_or(0, |p| p.column),
        });
        for caller in frames.iter().rev() {
            if stack.len() >= 64 {
                break;
            }
            let pos = caller.at.f.position(caller.pc.saturating_sub(1) as usize);
            stack.push(ThrowFrame {
                origin: caller.at.origin.clone(),
                function: caller.at.f.name.clone(),
                line: pos.map_or(0, |p| p.line),
                column: pos.map_or(0, |p| p.column),
            });
        }
        if stack.len() < 64 {
            self.collect_active_frames(vm, &mut stack, 64);
        }
        *self.last_throw_frames.borrow_mut() = stack;
        // If an embedder frame (`withheld: None`) threw on behalf of a page caller (e.g. DOMException),
        // attribute the throw to the innermost page frame on the call stack (or enclosing re-entrant native call).
        if at.origin.withheld.is_none() {
            for caller in frames.iter().rev() {
                if caller.at.origin.withheld.is_some() {
                    let pos = caller.at.f.position(caller.pc.saturating_sub(1) as usize);
                    *slot = Some(ThrowSite {
                        origin: caller.at.origin.clone(),
                        line: pos.map_or(0, |p| p.line),
                        column: pos.map_or(0, |p| p.column),
                    });
                    return;
                }
            }
            if let Some(site) = self.active_page_site(vm) {
                *slot = Some(site);
                return;
            }
        }
        *slot = Some(ThrowSite {
            origin: at.origin.clone(),
            line: top_pos.map_or(0, |p| p.line),
            column: top_pos.map_or(0, |p| p.column),
        });
    }

    pub(crate) fn set_throw(&self, site: Option<ThrowSite>) {
        *self.last_throw.borrow_mut() = site;
    }

    pub(crate) fn last_throw(&self) -> Option<ThrowSite> {
        self.last_throw.borrow().clone()
    }

    pub(crate) fn take_throw(&self) -> Option<ThrowSite> {
        self.last_throw.borrow_mut().take()
    }

    pub(crate) fn take_throw_frames(&self) -> Vec<ThrowFrame> {
        std::mem::take(&mut *self.last_throw_frames.borrow_mut())
    }

    pub(crate) fn current_frames<S: Store>(&self, vm: &Vm<S>) -> Vec<ThrowFrame> {
        let mut out = Vec::new();
        self.collect_active_frames(vm, &mut out, 64);
        out
    }

    pub(crate) fn active_origin<S: Store>(&self, vm: &Vm<S>) -> Option<ScriptOrigin> {
        match self.entries.borrow().last()? {
            OriginEntry::Jit { loaded_id, .. } => Some(vm.loaded(*loaded_id).origin.clone()),
            OriginEntry::Origin { origin } => Some(origin.clone()),
            OriginEntry::Trace { immediate, .. } => Some(immediate.clone()),
        }
    }

    pub(crate) fn active_page_site<S: Store>(&self, vm: &Vm<S>) -> Option<ThrowSite> {
        for entry in self.entries.borrow().iter().rev() {
            match entry {
                OriginEntry::Jit { loaded_id, pc, calls } => {
                    let mut site = None;
                    self.walk(*loaded_id, *pc, *calls, |id, pc| {
                        let at = vm.loaded(id);
                        if at.origin.withheld.is_some() {
                            let pos = at.f.position(pc as usize);
                            site = Some(ThrowSite {
                                origin: at.origin.clone(),
                                line: pos.map_or(0, |p| p.line),
                                column: pos.map_or(0, |p| p.column),
                            });
                        }
                        site.is_some()
                    });
                    if site.is_some() {
                        return site;
                    }
                }
                OriginEntry::Trace { page_site: Some(site), .. } => return Some(site.clone()),
                // A built-in ran the embedder's code: the page's is further out.
                OriginEntry::Trace { page_site: None, .. } => {}
                OriginEntry::Origin { origin } => {
                    return origin.withheld.map(|_| ThrowSite { origin: origin.clone(), line: 0, column: 0 });
                }
            }
        }
        None
    }

    pub(crate) fn enter_calls(&self, base: u32, code: u32, argc: u32, native_boundary: bool) -> CallStackGuard<'_> {
        let mut list = self.active_calls.borrow_mut();
        let saved = list.len();
        if native_boundary {
            list.push(ActiveCall { base: 0, code: ActiveCall::NATIVE, argc: 0, from: ActiveCall::NOWHERE });
        }
        list.push(ActiveCall { base, code, argc, from: ActiveCall::NOWHERE });
        CallStackGuard { state: self, saved }
    }

    #[inline]
    pub(crate) fn push_call(&self, base: u32, code: u32, argc: u32, from: u32) {
        self.active_calls.borrow_mut().push(ActiveCall { base, code, argc, from });
    }

    #[inline]
    pub(crate) fn pop_call(&self) {
        self.active_calls.borrow_mut().pop();
    }

    pub(crate) fn find_active<S: Store>(&self, store: &S, target_bits: u64) -> Option<(ActiveCall, Option<ActiveCall>)> {
        let list = self.active_calls.borrow();
        let regs = store.registers();
        for i in (0..list.len()).rev() {
            let call = list[i];
            if call.code == ActiveCall::NATIVE {
                continue;
            }
            if regs[call.base as usize].get().bits() == target_bits {
                let caller = i.checked_sub(1).and_then(|j| list.get(j).copied());
                return Some((call, caller));
            }
        }
        None
    }
}

impl<S: Store> Vm<S> {
    pub fn last_throw_site(&self) -> Option<ThrowSite> {
        self.origin.last_throw()
    }

    pub fn take_throw_site(&self) -> Option<ThrowSite> {
        self.origin.take_throw()
    }

    pub fn take_throw_frames(&self) -> Vec<ThrowFrame> {
        self.origin.take_throw_frames()
    }

    pub fn current_frames(&self) -> Vec<ThrowFrame> {
        self.origin.current_frames(self)
    }

    pub fn set_throw_site(&self, site: Option<ThrowSite>) {
        self.origin.set_throw(site);
    }

    pub fn clear_throw_site(&self) {
        self.origin.clear_throw();
    }

    pub fn current_origin(&self) -> Option<ScriptOrigin> {
        self.origin.active_origin(self)
    }

    pub fn current_page_site(&self) -> Option<ThrowSite> {
        self.origin.active_page_site(self)
    }

    pub fn with_origin<R>(&self, origin: ScriptOrigin, f: impl FnOnce() -> R) -> R {
        let _guard = self.origin.enter_origin(origin);
        f()
    }

    /// Registers the library's stack-trace capturer for VM-created errors.
    pub fn set_error_capture(&self, capture: super::ErrorCapture<S>) {
        self.error_capture.set(Some(capture));
    }

    /// Whether the pending exception is a VM-created `Error` whose stack has not been captured yet.
    #[inline]
    pub(super) fn pending_needs_stack(&self) -> bool {
        if self.error_capture.get().is_none() {
            return false;
        }
        let pending = self.store.take_pending();
        let needs = pending.is_object()
            && self.store.class(pending) == crate::store::Class::Error
            && self.store.slot(pending, 1).is_undefined();
        self.store.set_pending(pending);
        needs
    }

    /// Captures stack frames on a VM-created pending `Error` if it has not been captured yet.
    #[cold]
    pub(super) fn capture_pending_stack(&self, trace: Option<&Trace<'_>>) {
        let Some(capture) = self.error_capture.get() else { return };
        let pending = self.store.take_pending();
        let needs = pending.is_object()
            && self.store.class(pending) == crate::store::Class::Error
            && self.store.slot(pending, 1).is_undefined();
        if !needs {
            self.store.set_pending(pending);
            return;
        }
        let cx = crate::scope::Scope::open(self);
        let Ok(error) = cx.root(pending) else {
            self.store.set_pending(pending);
            return;
        };
        let args = trace.map(|t| crate::scope::Args::new(0, 0, false, Some(t)));
        let _ = capture(&cx, error, args.as_ref());
        self.store.set_pending(cx.peek(error));
    }

    #[cold]
    pub(super) fn capture_in_frame<'a>(
        &self,
        at: &'a Loaded,
        pc: usize,
        base: usize,
        top: usize,
        constructing: bool,
        bridge: super::Bridge<'a>,
        frames: &'a [super::Frame<'a>],
    ) {
        if !self.pending_needs_stack() {
            return;
        }
        let current = super::Frame {
            remaining: u64::MAX,
            at,
            pc: pc as u32,
            base: base as u32,
            top: top as u32,
            d: 0,
            construct: constructing,
            realm: self.store.active_realm() as u16,
            argc: 0,
        };
        let trace = Trace { bridge, current, callers: frames };
        self.capture_pending_stack(Some(&trace));
    }
}
