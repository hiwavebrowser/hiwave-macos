//! Script provenance (`ScriptOrigin`) and throw-site tracking (`ThrowSite`) for HTML error and
//! `unhandledrejection` reporting (`P0-3`).

use super::{Loaded, Trace, Vm};
use crate::store::Store;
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

#[derive(Default)]
pub(crate) struct OriginState {
    last_throw: RefCell<Option<ThrowSite>>,
    active_origin: RefCell<Option<ScriptOrigin>>,
    active_page_site: RefCell<Option<ThrowSite>>,
}

/// RAII guard restoring [`OriginState`]'s active call-site origin on return or unwind.
pub(crate) struct OriginGuard<'a> {
    state: &'a OriginState,
    prev_origin: Option<ScriptOrigin>,
    prev_page: Option<ThrowSite>,
}

impl Drop for OriginGuard<'_> {
    fn drop(&mut self) {
        *self.state.active_origin.borrow_mut() = self.prev_origin.take();
        *self.state.active_page_site.borrow_mut() = self.prev_page.take();
    }
}

impl OriginState {
    pub(crate) fn enter_trace(&self, trace: Option<&Trace<'_>>) -> Option<OriginGuard<'_>> {
        let trace = trace?;
        let immediate = Some(trace.current.at.origin.clone());
        let mut page_site = None;
        let mut depth = 0;
        while let Some((at, pc)) = trace.origin_frame(depth) {
            if at.origin.withheld.is_some() {
                let pos = at.f.position(pc as usize);
                page_site = Some(ThrowSite {
                    origin: at.origin.clone(),
                    line: pos.map_or(0, |p| p.line),
                    column: pos.map_or(0, |p| p.column),
                });
                break;
            }
            depth += 1;
        }
        let prev_origin = self.active_origin.borrow_mut().replace(immediate?);
        let prev_page = std::mem::replace(&mut *self.active_page_site.borrow_mut(), page_site);
        Some(OriginGuard { state: self, prev_origin, prev_page })
    }

    pub(crate) fn enter_origin(&self, origin: ScriptOrigin) -> OriginGuard<'_> {
        let page_site = origin
            .withheld
            .map(|_| ThrowSite { origin: origin.clone(), line: 0, column: 0 });
        let prev_origin = self.active_origin.borrow_mut().replace(origin);
        let prev_page = std::mem::replace(&mut *self.active_page_site.borrow_mut(), page_site);
        OriginGuard { state: self, prev_origin, prev_page }
    }

    pub(crate) fn clear_throw(&self) {
        *self.last_throw.borrow_mut() = None;
    }

    pub(crate) fn record_throw_in(&self, at: &Loaded, pc: u32, frames: &[super::Frame<'_>], outer: Option<&Trace<'_>>) {
        let mut slot = self.last_throw.borrow_mut();
        if slot.is_some() {
            return;
        }
        // If an embedder frame (`withheld: None`) threw on behalf of a page caller (e.g. DOMException),
        // attribute the throw to the innermost page frame on the call stack.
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
            if let Some(trace) = outer {
                let mut depth = 0;
                while let Some((caller_at, caller_pc)) = trace.origin_frame(depth) {
                    if caller_at.origin.withheld.is_some() {
                        let pos = caller_at.f.position(caller_pc as usize);
                        *slot = Some(ThrowSite {
                            origin: caller_at.origin.clone(),
                            line: pos.map_or(0, |p| p.line),
                            column: pos.map_or(0, |p| p.column),
                        });
                        return;
                    }
                    depth += 1;
                }
            }
        }
        let pos = at.f.position(pc as usize);
        *slot = Some(ThrowSite {
            origin: at.origin.clone(),
            line: pos.map_or(0, |p| p.line),
            column: pos.map_or(0, |p| p.column),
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

    pub(crate) fn active_origin(&self) -> Option<ScriptOrigin> {
        self.active_origin.borrow().clone()
    }

    pub(crate) fn active_page_site(&self) -> Option<ThrowSite> {
        self.active_page_site.borrow().clone()
    }
}

impl<S: Store> Vm<S> {
    pub fn last_throw_site(&self) -> Option<ThrowSite> {
        self.origin.last_throw()
    }

    pub fn take_throw_site(&self) -> Option<ThrowSite> {
        self.origin.take_throw()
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
}
