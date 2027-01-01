//! Script provenance (`ScriptOrigin`) and throw-site tracking (`ThrowSite`) for HTML error and
//! `unhandledrejection` reporting (`P0-3`), and the calls under way. [`OriginState::walk`] is the one source of these: for
//! reports, for the text of `Error.stack` and for the place of a console message.

use super::{Site, Step, Vm};
use crate::store::{Store, Word};
use std::cell::{Cell, RefCell};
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
    fn at<S: Store>(vm: &Vm<S>, (id, pc): Place) -> Self {
        let at = vm.loaded(id);
        let pos = at.f.position(pc as usize);
        ThrowSite { origin: at.origin.clone(), line: pos.map_or(0, |p| p.line), column: pos.map_or(0, |p| p.column) }
    }
}

impl ThrowFrame {
    fn at<S: Store>(vm: &Vm<S>, place: Place) -> Self {
        let ThrowSite { origin, line, column } = ThrowSite::at(vm, place);
        ThrowFrame { origin, function: vm.loaded(place.0).f.name.clone(), line, column }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ActiveCall {
    pub(crate) base: u32,
    pub(crate) code: u32,
    /// The number of arguments, and [`ActiveCall::CONSTRUCT`].
    argc: u32,
    /// Where the caller goes on, when that is the call before this one; or [`ActiveCall::NOWHERE`].
    from: u32,
}

impl ActiveCall {
    pub(crate) const NATIVE: u32 = u32::MAX;
    const NOWHERE: u32 = u32::MAX;
    const CONSTRUCT: u32 = 1 << 31;

    #[inline]
    fn new(base: u32, code: u32, argc: u32, construct: bool, from: u32) -> Self {
        ActiveCall { base, code, argc: argc | u32::from(construct) << 31, from }
    }

    pub(crate) fn argc(&self) -> u32 {
        self.argc & !Self::CONSTRUCT
    }

    fn site(&self, pc: u32) -> Site {
        Site { id: self.code, pc, base: self.base, construct: self.argc & Self::CONSTRUCT != 0 }
    }
}

/// Something that a function of the interpreter does and that may run other code. Under it are the script frames of the
/// function's run, and then what called that. Compiled code has its frames in [`Vm::jit_frames`] instead.
enum OriginEntry {
    /// `calls`: how many of [`OriginState::active_calls`] there are, the last being this function's.
    Script { loaded_id: u32, pc: u32, calls: u32 },
    /// A native method that calls back.
    Method(&'static str),
    Origin { origin: ScriptOrigin },
}

/// What was there when a helper of compiled code began.
#[derive(Clone, Copy)]
pub(super) struct Under {
    /// The number of entries: those after them are of code that the helper runs.
    entries: u32,
    /// As in [`OriginEntry::Script`]: the last of the calls is that of the function that machine code was entered for.
    calls: u32,
}

/// A function by its number, and an instruction of it.
pub(crate) type Place = (u32, u32);

/// Where the last exception was thrown.
enum Thrown {
    At(Place),
    Told(ThrowSite),
}

/// Where an exception was thrown and its frames, while other code runs before it goes on.
pub struct KeptThrow {
    at: Option<Thrown>,
    frames: Vec<Place>,
}

impl Thrown {
    fn site<S: Store>(&self, vm: &Vm<S>) -> ThrowSite {
        match self {
            Thrown::At((id, pc)) => ThrowSite::at(vm, (*id, *pc)),
            Thrown::Told(site) => site.clone(),
        }
    }
}

#[derive(Default)]
pub(crate) struct OriginState {
    last_throw: RefCell<Option<Thrown>>,
    last_throw_frames: RefCell<Vec<Place>>,
    entries: RefCell<Vec<OriginEntry>>,
    active_calls: RefCell<Vec<ActiveCall>>,
    /// Where the interpreter's function is, as long as it constructs or defines a member: nearly always that runs no code
    /// of the page. A `new.target` that is asked for its `prototype`, and a proxy, make an entry of it.
    pub(super) aside: Cell<Option<Place>>,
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

/// RAII guard taking back the pushed [`OriginEntry`] on return or unwind (zero heap cloning on hot JIT paths).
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
    #[inline]
    fn enter(&self, entry: OriginEntry) -> OriginGuard<'_> {
        self.entries.borrow_mut().push(entry);
        OriginGuard { state: self }
    }

    pub(crate) fn enter_origin(&self, origin: ScriptOrigin) -> OriginGuard<'_> {
        self.enter(OriginEntry::Origin { origin })
    }

    pub(crate) fn enter_method(&self, name: &'static str) -> OriginGuard<'_> {
        self.enter(OriginEntry::Method(name))
    }

    /// See [`OriginState::aside`]. `None` when something else has called, which has noted itself.
    pub(crate) fn enter_aside(&self) -> Option<OriginGuard<'_>> {
        self.aside.take().map(|(id, pc)| self.enter_interpreted(id, pc))
    }

    /// What machine code that is entered now has under it, as long as it runs.
    #[inline]
    pub(super) fn under(&self) -> Under {
        Under { entries: self.entries.borrow().len() as u32, calls: self.active_calls.borrow().len() as u32 }
    }

    /// Notes what a function does that the interpreter runs, at the instruction `pc`.
    pub(crate) fn enter_interpreted(&self, loaded_id: u32, pc: u32) -> OriginGuard<'_> {
        let calls = self.active_calls.borrow().len() as u32;
        self.enter(OriginEntry::Script { loaded_id, pc, calls })
    }

    /// Goes through all script frames and the native methods that have a name between them, innermost first, until
    /// `stop` says so or an embedder's [`OriginEntry::Origin`] ends them, which is returned.
    pub(crate) fn walk<S: Store>(&self, vm: &Vm<S>, stop: impl FnMut(Step) -> bool) -> Option<ScriptOrigin> {
        self.walk_from(vm, None, stop)
    }

    /// `running`: the interpreter's function, when it has not noted itself.
    fn walk_from<S: Store>(&self, vm: &Vm<S>, mut running: Option<Place>, mut stop: impl FnMut(Step) -> bool) -> Option<ScriptOrigin> {
        let (list, entries) = (self.active_calls.borrow(), self.entries.borrow());
        let (mut entry, mut compiled) = (entries.len(), vm.jit_frames.len());
        // The function of an entry is the last of its calls.
        let interpreted = |(id, pc): Place, calls: u32| {
            let call = (calls as usize).checked_sub(1).and_then(|last| list.get(last));
            let (base, construct) = call.map_or((0, false), |call| (call.base, call.argc & ActiveCall::CONSTRUCT != 0));
            Step::Script(Site { id, pc, base, construct })
        };
        loop {
            let inner = if running.is_some() { None } else { compiled.checked_sub(1) };
            let inner = inner.and_then(|number| {
                vm.jit_frames.read(number, |frame, under| {
                    // Entries made since are of code that the helper runs: they come first.
                    (under.entries as usize == entry).then(|| {
                        let mut frames = std::iter::successors(Some(frame), |frame| frame.caller());
                        let site = |f: &sg_jit::JitFrame<'_>| Site { id: f.loaded_id, pc: f.pc, base: f.base, construct: f.constructing };
                        (frames.any(|frame| stop(Step::Script(site(&frame)))), under.calls)
                    })
                })?
            });
            let (stopped, calls) = match inner {
                Some(inner) => {
                    compiled -= 1;
                    inner
                }
                None if running.is_some() => {
                    let calls = list.len() as u32;
                    (running.take().is_some_and(|place| stop(interpreted(place, calls))), calls)
                }
                None => match entry.checked_sub(1).map(|i| &entries[i]) {
                    Some(OriginEntry::Script { loaded_id, pc, calls }) => {
                        entry -= 1;
                        (stop(interpreted((*loaded_id, *pc), *calls)), *calls)
                    }
                    Some(OriginEntry::Method(name)) => {
                        entry -= 1;
                        (stop(Step::Method(name)), 0)
                    }
                    Some(OriginEntry::Origin { origin }) => return Some(origin.clone()),
                    None => return None,
                },
            };
            if stopped {
                return None;
            }
            // The callers of the run's function, which the interpreter runs all of.
            for i in (1..calls as usize).rev() {
                let (Some(call), Some(caller)) = (list.get(i), list.get(i - 1)) else { break };
                if call.from == ActiveCall::NOWHERE {
                    break;
                }
                if stop(Step::Script(caller.site(call.from.saturating_sub(1)))) {
                    return None;
                }
            }
        }
    }

    /// Takes what is noted of the last throw, for [`OriginState::put_throw`].
    fn keep_throw(&self) -> KeptThrow {
        KeptThrow { at: self.last_throw.borrow_mut().take(), frames: std::mem::take(&mut *self.last_throw_frames.borrow_mut()) }
    }

    fn put_throw(&self, kept: KeptThrow) {
        *self.last_throw.borrow_mut() = kept.at;
        *self.last_throw_frames.borrow_mut() = kept.frames;
    }

    pub(crate) fn clear_throw(&self) {
        *self.last_throw.borrow_mut() = None;
        self.last_throw_frames.borrow_mut().clear();
    }

    fn collect_active_frames<S: Store>(&self, vm: &Vm<S>, running: Option<Place>, out: &mut Vec<Place>) {
        self.walk_from(vm, running, |step| {
            if let Step::Script(site) = step {
                out.push((site.id, site.pc));
            }
            out.len() >= MAX_FRAMES
        });
    }

    /// Notes where a throw is, unless it is noted already. `running` as for [`OriginState::walk_from`].
    fn record_throw<S: Store>(&self, vm: &Vm<S>, running: Option<Place>) {
        if self.last_throw.borrow().is_some() {
            return;
        }
        let mut frames = self.last_throw_frames.borrow_mut();
        frames.clear();
        self.collect_active_frames(vm, running, &mut frames);
        // If an embedder frame (`withheld: None`) threw on behalf of a page caller (e.g. DOMException),
        // attribute the throw to the innermost page frame on the call stack (or enclosing re-entrant native call).
        let of_page = |place: &Place| vm.loaded(place.0).origin.withheld.is_some();
        let page = frames.iter().copied().find(of_page).map(Thrown::At);
        let page = page.or_else(|| self.active_page_site(vm).map(Thrown::Told));
        *self.last_throw.borrow_mut() = page.or_else(|| frames.first().copied().map(Thrown::At));
    }

    pub(crate) fn set_throw(&self, site: Option<ThrowSite>) {
        *self.last_throw.borrow_mut() = site.map(Thrown::Told);
    }

    pub(crate) fn last_throw<S: Store>(&self, vm: &Vm<S>) -> Option<ThrowSite> {
        self.last_throw.borrow().as_ref().map(|thrown| thrown.site(vm))
    }

    pub(crate) fn take_throw<S: Store>(&self, vm: &Vm<S>) -> Option<ThrowSite> {
        self.last_throw.borrow_mut().take().map(|thrown| thrown.site(vm))
    }

    pub(crate) fn take_throw_frames<S: Store>(&self, vm: &Vm<S>) -> Vec<ThrowFrame> {
        let places = std::mem::take(&mut *self.last_throw_frames.borrow_mut());
        places.into_iter().map(|place| ThrowFrame::at(vm, place)).collect()
    }

    pub(crate) fn current_frames<S: Store>(&self, vm: &Vm<S>) -> Vec<ThrowFrame> {
        let mut places = Vec::new();
        self.collect_active_frames(vm, None, &mut places);
        places.into_iter().map(|place| ThrowFrame::at(vm, place)).collect()
    }

    pub(crate) fn active_origin<S: Store>(&self, vm: &Vm<S>) -> Option<ScriptOrigin> {
        let mut innermost = None;
        let embedder = self.walk(vm, |step| {
            if let Step::Script(site) = step {
                innermost = Some(vm.loaded(site.id).origin.clone());
            }
            innermost.is_some()
        });
        innermost.or(embedder)
    }

    /// Where the page's innermost code is, past any of the embedder's.
    pub(crate) fn active_page_site<S: Store>(&self, vm: &Vm<S>) -> Option<ThrowSite> {
        let mut found = None;
        let embedder = self.walk(vm, |step| {
            found = match step {
                Step::Script(site) if vm.loaded(site.id).origin.withheld.is_some() => Some(ThrowSite::at(vm, (site.id, site.pc))),
                _ => None,
            };
            found.is_some()
        });
        let named = embedder.filter(|origin| origin.withheld.is_some());
        found.or_else(|| named.map(|origin| ThrowSite { origin, line: 0, column: 0 }))
    }

    pub(crate) fn enter_calls(&self, base: u32, code: u32, argc: u32, construct: bool, native_boundary: bool) -> CallStackGuard<'_> {
        let mut list = self.active_calls.borrow_mut();
        let saved = list.len();
        if native_boundary {
            list.push(ActiveCall::new(0, ActiveCall::NATIVE, 0, false, ActiveCall::NOWHERE));
        }
        list.push(ActiveCall::new(base, code, argc, construct, ActiveCall::NOWHERE));
        CallStackGuard { state: self, saved }
    }

    #[inline]
    pub(crate) fn push_call(&self, base: u32, code: u32, argc: u32, construct: bool, from: u32) {
        self.active_calls.borrow_mut().push(ActiveCall::new(base, code, argc, construct, from));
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
        self.origin.last_throw(self)
    }

    pub fn take_throw_site(&self) -> Option<ThrowSite> {
        self.origin.take_throw(self)
    }

    pub fn take_throw_frames(&self) -> Vec<ThrowFrame> {
        self.origin.take_throw_frames(self)
    }

    pub fn current_frames(&self) -> Vec<ThrowFrame> {
        self.origin.current_frames(self)
    }

    pub fn set_throw_site(&self, site: Option<ThrowSite>) {
        self.origin.set_throw(site);
    }

    /// Takes the place and the frames of an exception that was caught, for code that runs before it is thrown again.
    pub fn keep_throw(&self) -> KeptThrow {
        self.origin.keep_throw()
    }

    /// Puts back what [`Vm::keep_throw`] took: the exception goes on as if it had not been caught.
    pub fn put_throw(&self, kept: KeptThrow) {
        self.origin.put_throw(kept);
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
    pub(super) fn capture_pending_stack(&self) {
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
        let _ = capture(&cx, error);
        self.store.set_pending(cx.peek(error));
    }

    /// Notes where the pending exception was thrown and gives an `Error` of the VM's own its stack. `place`: of the
    /// interpreter's function, by its number and instruction; one of compiled code is in [`Vm::jit_frames`].
    #[cold]
    pub(super) fn note_throw(&self, place: Option<(u32, u32)>) {
        self.origin.record_throw(self, place);
        if self.pending_needs_stack() {
            let _frame = place.map(|(id, pc)| self.origin.enter_interpreted(id, pc));
            self.capture_pending_stack();
        }
    }
}
