//! Script provenance (`ScriptOrigin`) and throw-site tracking (`ThrowSite`) for HTML error and
//! `unhandledrejection` reporting (`P0-3`).

use super::{CompiledCall, Site, Trace, Vm, Walk};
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

/// The most frames a report has.
const MAX_FRAMES: usize = 64;

impl ThrowSite {
    fn of(site: Site<'_>) -> Self {
        let pos = site.at.f.position(site.pc as usize);
        ThrowSite { origin: site.at.origin.clone(), line: pos.map_or(0, |p| p.line), column: pos.map_or(0, |p| p.column) }
    }
}

impl ThrowFrame {
    fn of(site: Site<'_>) -> Self {
        let ThrowSite { origin, line, column } = ThrowSite::of(site);
        ThrowFrame { origin, function: site.at.f.name.clone(), line, column }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ActiveCall {
    pub(crate) base: u32,
    pub(crate) code: u32,
    pub(crate) argc: u32,
}

impl ActiveCall {
    pub(crate) const NATIVE: u32 = u32::MAX;
}

enum OriginEntry {
    /// One script frame of a call that compiled code makes.
    Script { loaded_id: u32, pc: u32 },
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

/// RAII guard taking back the pushed [`OriginEntry`]s on return or unwind (zero heap cloning on hot JIT paths).
pub(crate) struct OriginGuard<'a> {
    state: &'a OriginState,
    saved: usize,
}

impl Drop for OriginGuard<'_> {
    #[inline]
    fn drop(&mut self) {
        self.state.entries.borrow_mut().truncate(self.saved);
    }
}

impl OriginState {
    /// `None` for a trace without a frame of the interpreter: what calls has made its entries.
    pub(crate) fn enter_trace(&self, trace: Option<&Trace<'_>>) -> Option<OriginGuard<'_>> {
        let trace = trace?;
        let immediate = trace.current.as_ref()?.at.origin.clone();
        let page_site = trace.walk().find(|site| site.at.origin.withheld.is_some()).map(ThrowSite::of);
        let frames = trace.own().take(MAX_FRAMES).map(ThrowFrame::of).collect();
        Some(self.enter(OriginEntry::Trace { immediate, page_site, frames }))
    }

    fn enter(&self, entry: OriginEntry) -> OriginGuard<'_> {
        let mut entries = self.entries.borrow_mut();
        let saved = entries.len();
        entries.push(entry);
        OriginGuard { state: self, saved }
    }

    pub(crate) fn enter_origin(&self, origin: ScriptOrigin) -> OriginGuard<'_> {
        self.enter(OriginEntry::Origin { origin })
    }

    /// Notes the innermost script frames of a call that compiled code makes, with the calling instructions and
    /// nothing else: what a report wants of them is made only if there is one.
    #[inline]
    pub(super) fn enter_compiled(&self, call: &CompiledCall<'_>) -> OriginGuard<'_> {
        let mut entries = self.entries.borrow_mut();
        let saved = entries.len();
        let frames = Walk::of_run(call).take(MAX_FRAMES);
        entries.extend(frames.map(|site| OriginEntry::Script { loaded_id: site.at.id, pc: site.pc }));
        entries[saved..].reverse();
        OriginGuard { state: self, saved }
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
                OriginEntry::Script { loaded_id, pc } => {
                    out.push(ThrowFrame::of(Site { at: vm.loaded(*loaded_id), pc: *pc, base: 0, construct: false }));
                }
                OriginEntry::Trace { frames, .. } => {
                    let room = limit - out.len();
                    out.extend(frames.iter().take(room).cloned());
                }
                OriginEntry::Origin { .. } => break,
            }
        }
    }

    /// Notes where a throw is, unless it is noted already. The frames of `trace` that are not its own are entries.
    fn record_throw<S: Store>(&self, vm: &Vm<S>, trace: &Trace<'_>) {
        if self.last_throw.borrow().is_some() {
            return;
        }
        let mut stack: Vec<ThrowFrame> = trace.own().take(MAX_FRAMES).map(ThrowFrame::of).collect();
        self.collect_active_frames(vm, &mut stack, MAX_FRAMES);
        // If an embedder frame (`withheld: None`) threw on behalf of a page caller (e.g. DOMException),
        // attribute the throw to the innermost page frame on the call stack (or enclosing re-entrant native call).
        let site = trace
            .own()
            .find(|site| site.at.origin.withheld.is_some())
            .map(ThrowSite::of)
            .or_else(|| self.active_page_site(vm))
            .or_else(|| trace.walk().next().map(ThrowSite::of));
        *self.last_throw.borrow_mut() = site;
        *self.last_throw_frames.borrow_mut() = stack;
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
        self.collect_active_frames(vm, &mut out, MAX_FRAMES);
        out
    }

    pub(crate) fn active_origin<S: Store>(&self, vm: &Vm<S>) -> Option<ScriptOrigin> {
        match self.entries.borrow().last()? {
            OriginEntry::Script { loaded_id, .. } => Some(vm.loaded(*loaded_id).origin.clone()),
            OriginEntry::Origin { origin } => Some(origin.clone()),
            OriginEntry::Trace { immediate, .. } => Some(immediate.clone()),
        }
    }

    pub(crate) fn active_page_site<S: Store>(&self, vm: &Vm<S>) -> Option<ThrowSite> {
        for entry in self.entries.borrow().iter().rev() {
            match entry {
                OriginEntry::Script { loaded_id, pc } => {
                    let at = vm.loaded(*loaded_id);
                    if at.origin.withheld.is_some() {
                        return Some(ThrowSite::of(Site { at, pc: *pc, base: 0, construct: false }));
                    }
                }
                OriginEntry::Trace { page_site, .. } => return page_site.clone(),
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
            list.push(ActiveCall { base: 0, code: ActiveCall::NATIVE, argc: 0 });
        }
        list.push(ActiveCall { base, code, argc });
        CallStackGuard { state: self, saved }
    }

    #[inline]
    pub(crate) fn push_call(&self, base: u32, code: u32, argc: u32) {
        self.active_calls.borrow_mut().push(ActiveCall { base, code, argc });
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

    /// Notes where the pending exception was thrown and gives an `Error` of the VM's own its stack.
    #[cold]
    pub(super) fn note_throw(&self, trace: &Trace<'_>) {
        self.origin.record_throw(self, trace);
        if self.pending_needs_stack() {
            self.capture_pending_stack(Some(trace));
        }
    }
}
