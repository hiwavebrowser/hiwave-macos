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
}

impl ActiveCall {
    pub(crate) const NATIVE: u32 = u32::MAX;
}

#[derive(Default)]
pub(crate) struct OriginState {
    last_throw: RefCell<Option<ThrowSite>>,
    last_throw_frames: RefCell<Vec<ThrowFrame>>,
    active_origin: RefCell<Option<ScriptOrigin>>,
    active_page_site: RefCell<Option<ThrowSite>>,
    active_frames: RefCell<Vec<ThrowFrame>>,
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

/// RAII guard restoring [`OriginState`]'s active call-site origin on return or unwind.
pub(crate) struct OriginGuard<'a> {
    state: &'a OriginState,
    prev_origin: Option<ScriptOrigin>,
    prev_page: Option<ThrowSite>,
    prev_frames: Vec<ThrowFrame>,
}

impl Drop for OriginGuard<'_> {
    fn drop(&mut self) {
        *self.state.active_origin.borrow_mut() = self.prev_origin.take();
        *self.state.active_page_site.borrow_mut() = self.prev_page.take();
        *self.state.active_frames.borrow_mut() = std::mem::take(&mut self.prev_frames);
    }
}

impl OriginState {
    pub(crate) fn enter_trace(&self, trace: Option<&Trace<'_>>) -> Option<OriginGuard<'_>> {
        let trace = trace?;
        let immediate = Some(trace.current.at.origin.clone());
        let mut page_site = None;
        let mut captured = Vec::new();
        let mut depth = 0;
        while let Some((at, pc)) = trace.origin_frame(depth) {
            let pos = at.f.position(pc as usize);
            let line = pos.map_or(0, |p| p.line);
            let column = pos.map_or(0, |p| p.column);
            if page_site.is_none() && at.origin.withheld.is_some() {
                page_site = Some(ThrowSite {
                    origin: at.origin.clone(),
                    line,
                    column,
                });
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
        let prev_origin = self.active_origin.borrow_mut().replace(immediate?);
        let prev_page = std::mem::replace(&mut *self.active_page_site.borrow_mut(), page_site);
        let prev_frames = {
            let mut active = self.active_frames.borrow_mut();
            let old = active.clone();
            if captured.len() < 64 {
                let room = 64 - captured.len();
                captured.extend(old.iter().take(room).cloned());
            }
            *active = captured;
            old
        };
        Some(OriginGuard { state: self, prev_origin, prev_page, prev_frames })
    }

    pub(crate) fn enter_origin(&self, origin: ScriptOrigin) -> OriginGuard<'_> {
        let page_site = origin
            .withheld
            .map(|_| ThrowSite { origin: origin.clone(), line: 0, column: 0 });
        let prev_origin = self.active_origin.borrow_mut().replace(origin);
        let prev_page = std::mem::replace(&mut *self.active_page_site.borrow_mut(), page_site);
        let prev_frames = std::mem::take(&mut *self.active_frames.borrow_mut());
        OriginGuard { state: self, prev_origin, prev_page, prev_frames }
    }

    /// Pushes the active JIT frame's script provenance before a JIT slow-path call into native/script code,
    /// preserving any outer page site and frame chain.
    pub(crate) fn enter_jit_frame(&self, at: &Loaded, pc: u32) -> OriginGuard<'_> {
        let pos = at.f.position(pc as usize);
        let line = pos.map_or(0, |p| p.line);
        let column = pos.map_or(0, |p| p.column);
        let prev_origin = self.active_origin.borrow_mut().replace(at.origin.clone());
        let prev_page = {
            let mut slot = self.active_page_site.borrow_mut();
            let old = slot.clone();
            if at.origin.withheld.is_some() {
                *slot = Some(ThrowSite { origin: at.origin.clone(), line, column });
            }
            old
        };
        let prev_frames = {
            let mut active = self.active_frames.borrow_mut();
            let old = active.clone();
            if active.len() < 64 {
                active.insert(
                    0,
                    ThrowFrame { origin: at.origin.clone(), function: at.f.name.clone(), line, column },
                );
            }
            old
        };
        OriginGuard { state: self, prev_origin, prev_page, prev_frames }
    }

    pub(crate) fn clear_throw(&self) {
        *self.last_throw.borrow_mut() = None;
        self.last_throw_frames.borrow_mut().clear();
    }

    pub(super) fn record_throw_in(&self, at: &Loaded, pc: u32, frames: &[super::Frame<'_>]) {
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
            let room = 64 - stack.len();
            stack.extend(self.active_frames.borrow().iter().take(room).cloned());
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
            if let Some(site) = self.active_page_site.borrow().clone() {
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

    pub(crate) fn current_frames(&self) -> Vec<ThrowFrame> {
        self.active_frames.borrow().clone()
    }

    pub(crate) fn active_origin(&self) -> Option<ScriptOrigin> {
        self.active_origin.borrow().clone()
    }

    pub(crate) fn active_page_site(&self) -> Option<ThrowSite> {
        self.active_page_site.borrow().clone()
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
        self.origin.current_frames()
    }

    pub fn set_throw_site(&self, site: Option<ThrowSite>) {
        self.origin.set_throw(site);
    }

    pub fn clear_throw_site(&self) {
        self.origin.clear_throw();
    }

    pub fn current_origin(&self) -> Option<ScriptOrigin> {
        self.origin.active_origin()
    }

    pub fn current_page_site(&self) -> Option<ThrowSite> {
        self.origin.active_page_site()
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
