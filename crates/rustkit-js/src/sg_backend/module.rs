//! ES module host for the Striped Gorilla (`sg`) backend, implementing the HTML module loading, import-map,
//! integrity, dynamic `import()`, and evaluation surface on `sg_bytecode::compile_module` and
//! `sg_vm::Vm::{add_module, link, evaluate}`.

use super::convert::format_halt;
use super::host::SgHostState;
use crate::module_rules::{
    of_realm, DynamicImportFailure, FetchedModule, ModuleHandle, ModuleState, RealmModuleRules, WantedModule,
    ELEMENT_SRC,
};
use crate::{JsError, JsRuntime};
use sg_bytecode::{compile_module, CompileError};
use sg_store::HeapStore;
use sg_vm::{Args, ErrorKind, Halt, Local, ModuleId, Persistent, Scope, Vm};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Default)]
pub(crate) struct SgModuleHost {
    pub(crate) rules: RealmModuleRules<usize>,
    /// Loaded modules by `(sg_realm_idx, canonical_url)`.
    modules: HashMap<(usize, String), LoadedModule>,
    /// Modules already linked and evaluated.
    evaluated: HashSet<ModuleId>,
    /// Root handles started by `begin_module_served`, keyed by `(sg_realm_idx, url)`.
    roots: HashMap<(usize, String), RootEntry>,
    /// Modules currently waiting on missing dependencies.
    pending: Vec<(usize, String)>,
    /// Pending dynamic `import()` promises waiting for their module graph to finish loading.
    dynamic_waiters: Vec<PendingImport>,
    /// Failures recorded for dynamic imports.
    dynamic_failures: Vec<DynamicImportFailure>,
    /// Realms waiting for each `(url, integrity)` request handed to the host.
    waiting_realms: HashMap<WantedModule, Vec<usize>>,
}

struct PendingImport {
    realm: usize,
    specifier: String,
    url: String,
    promise: Persistent,
    origin: Option<sg_vm::ScriptOrigin>,
}

struct LoadedModule {
    id: ModuleId,
    /// Served URL (post-redirect) used as referrer for its own imports.
    served: String,
    /// All resolved dependency URLs (for transitive readiness checks).
    deps: Vec<String>,
    /// Unresolved `(request_index, resolved_url)` pairs still waiting for `supply_module`.
    missing: Vec<(usize, String)>,
}

enum LoadError {
    Syntax(String),
    Resolve(String),
}

enum RootEntry {
    Loading(ModuleId),
    Done,
    Failed(String),
    Threw(String),
}

impl SgModuleHost {
    pub(crate) fn drop_realm(&mut self, vm: &Vm<HeapStore>, realm: usize) {
        self.rules.forget_realm(&realm);
        self.modules.retain(|(r, _), _| *r != realm);
        self.roots.retain(|(r, _), _| *r != realm);
        self.pending.retain(|(r, _)| *r != realm);
        self.waiting_realms.retain(|_, list| {
            list.retain(|r| *r != realm);
            !list.is_empty()
        });
        let mut keep = Vec::new();
        for w in self.dynamic_waiters.drain(..) {
            if w.realm == realm {
                vm.unpin(w.promise);
            } else {
                keep.push(w);
            }
        }
        self.dynamic_waiters = keep;
    }

    pub(crate) fn take_waiting_realms(&mut self, wanted: &WantedModule) -> Vec<usize> {
        self.waiting_realms.remove(wanted).unwrap_or_default()
    }

    pub(crate) fn unpin_all(&mut self, vm: &Vm<HeapStore>) {
        for w in self.dynamic_waiters.drain(..) {
            vm.unpin(w.promise);
        }
    }

    pub(crate) fn set_base(&mut self, url: &str) {
        self.rules.set_base(url);
    }

    pub(crate) fn add_import_map(&mut self, realm: usize, text: &str) -> Result<Vec<String>, String> {
        self.rules.add_import_map(realm, text)
    }

    fn resolve(&self, realm: usize, referrer: Option<&str>, specifier: &str) -> Result<String, String> {
        let (_, res) = self.rules.resolve_specifier(&realm, specifier, referrer);
        res
    }

    fn integrity_for(&self, realm: usize, url: &str) -> Option<String> {
        let elems = self.rules.elements.borrow();
        if let Some(list) = elems.get(url) {
            if let Some(Some(val)) = of_realm(list, &realm) {
                return Some(val.clone());
            }
        }
        let maps = self.rules.import_maps.borrow();
        of_realm(&maps, &realm).and_then(|m| m.integrity(url).map(str::to_owned))
    }

    fn load_source(
        &mut self,
        vm: &Vm<HeapStore>,
        realm: usize,
        url: &str,
        served: &str,
        source: &str,
    ) -> Result<ModuleId, LoadError> {
        if let Some(existing) = self.modules.get(&(realm, url.to_owned())) {
            return Ok(existing.id);
        }
        let code = compile_module(source, crate::limits::native_stack_budget()).map_err(|e| {
            LoadError::Syntax(match e {
                CompileError::Syntax(msg) => format!("SyntaxError: {msg}"),
                CompileError::TooDeep => "RangeError: Maximum call stack size exceeded".to_owned(),
                CompileError::TooLarge => "RangeError: Script too large".to_owned(),
                CompileError::Unsupported(what) => format!("Unsupported: {what}"),
            })
        })?;
        let id = vm
            .add_module(code, served)
            .map_err(|e| LoadError::Syntax(format!("module verification failed: {e:?}")))?;
        let requests = vm.module_requests(id);
        let mut resolved_all = Vec::with_capacity(requests.len());
        for req in requests {
            let spec = String::from_utf16_lossy(&req);
            let resolved = self
                .resolve(realm, Some(served), &spec)
                .map_err(LoadError::Resolve)?;
            resolved_all.push(resolved);
        }
        let mut missing = Vec::new();
        for (idx, resolved) in resolved_all.iter().enumerate() {
            if let Some(dep) = self.modules.get(&(realm, resolved.clone())) {
                vm.set_module(id, idx, dep.id);
            } else {
                missing.push((idx, resolved.clone()));
                self.request_if_new(realm, resolved);
            }
        }
        let has_missing = !missing.is_empty();
        self.modules.insert(
            (realm, url.to_owned()),
            LoadedModule { id, served: served.to_owned(), deps: resolved_all, missing },
        );
        if has_missing {
            self.pending.push((realm, url.to_owned()));
        }
        Ok(id)
    }

    fn request_if_new(&mut self, realm: usize, url: &str) {
        let should_ask = {
            let mut asked = self.rules.asked.borrow_mut();
            let entry = asked.entry(url.to_owned()).or_default();
            if entry.contains(&realm) {
                false
            } else {
                entry.push(realm);
                true
            }
        };
        if should_ask {
            let integrity = self.integrity_for(realm, url);
            let wanted = WantedModule { url: url.to_owned(), integrity };
            self.rules.requested.borrow_mut().push(wanted.clone());
            self.waiting_realms.entry(wanted).or_default().push(realm);
        }
    }

    fn wire_newly_loaded(&mut self, vm: &Vm<HeapStore>, realm: usize, dep_url: &str, dep_id: ModuleId) {
        let mut still_pending = Vec::new();
        for (r, url) in self.pending.drain(..) {
            if r == realm {
                if let Some(m) = self.modules.get_mut(&(r, url.clone())) {
                    m.missing.retain(|(idx, wanted)| {
                        if wanted == dep_url {
                            vm.set_module(m.id, *idx, dep_id);
                            false
                        } else {
                            true
                        }
                    });
                    if !m.missing.is_empty() {
                        still_pending.push((r, url));
                    }
                }
            } else {
                still_pending.push((r, url));
            }
        }
        self.pending = still_pending;
    }

    fn graph_ready(&self, realm: usize, url: &str, seen: &mut HashSet<String>) -> Result<bool, String> {
        if !seen.insert(url.to_owned()) {
            return Ok(true);
        }
        if let Some(failed) = self.rules.failed.borrow().get(url).and_then(|l| of_realm(l, &realm)) {
            return Err(failed.clone());
        }
        let Some(m) = self.modules.get(&(realm, url.to_owned())) else {
            return Ok(false);
        };
        if !m.missing.is_empty() {
            for (_, dep) in &m.missing {
                if let Some(failed) = self.rules.failed.borrow().get(dep).and_then(|l| of_realm(l, &realm)) {
                    return Err(failed.clone());
                }
            }
            return Ok(false);
        }
        let _ = &m.served;
        for dep in &m.deps {
            if !self.graph_ready(realm, dep, seen)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(crate) fn begin_module_served(
        &mut self,
        vm: &Vm<HeapStore>,
        realm: usize,
        url: &str,
        served: &str,
        source: &str,
    ) -> Result<ModuleHandle, String> {
        let key = (realm, url.to_owned());
        if self.modules.contains_key(&key) && self.roots.contains_key(&key) {
            return Ok(ModuleHandle(url.to_owned(), realm));
        }
        match self.load_source(vm, realm, url, served, source) {
            Ok(id) => {
                self.roots.insert(key, RootEntry::Loading(id));
                Ok(ModuleHandle(url.to_owned(), realm))
            }
            Err(LoadError::Syntax(err)) => Err(err),
            Err(LoadError::Resolve(err)) => {
                self.roots.insert(key, RootEntry::Failed(err));
                Ok(ModuleHandle(url.to_owned(), realm))
            }
        }
    }

    fn record_supply(
        &mut self,
        vm: &Vm<HeapStore>,
        realm: usize,
        url: &str,
        outcome: Result<FetchedModule, String>,
    ) {
        match outcome {
            Ok(fetched) => match self.load_source(vm, realm, url, &fetched.final_url, &fetched.source) {
                Ok(id) => self.wire_newly_loaded(vm, realm, url, id),
                Err(LoadError::Syntax(err) | LoadError::Resolve(err)) => {
                    self.rules
                        .failed
                        .borrow_mut()
                        .entry(url.to_owned())
                        .or_default()
                        .push((realm, err));
                }
            },
            Err(err) => {
                self.rules
                    .failed
                    .borrow_mut()
                    .entry(url.to_owned())
                    .or_default()
                    .push((realm, err));
            }
        }
    }
}

fn make_type_error<'s>(cx: &'s Scope<'_, HeapStore>, msg: &str) -> Result<Local<'s>, Halt> {
    let _ = cx.error(ErrorKind::Type, msg);
    cx.caught()
}

fn ensure_evaluated(
    modules: &Rc<RefCell<SgModuleHost>>,
    vm: &Vm<HeapStore>,
    id: ModuleId,
) -> Result<(), Halt> {
    if modules.borrow().evaluated.contains(&id) {
        return Ok(());
    }
    vm.link(id)?;
    vm.evaluate(id)?;
    modules.borrow_mut().evaluated.insert(id);
    Ok(())
}

/// Host handler for dynamic `import(specifier)` installed on `Vm::set_dynamic_import`.
pub(crate) fn sg_dynamic_import<'s>(
    cx: &'s Scope<'_, HeapStore>,
    specifier: Local<'s>,
) -> Result<Local<'s>, Halt> {
    let promise = sg_builtins::new_promise(cx)?;
    let spec_str = match cx.to_units(specifier) {
        Ok(u) => String::from_utf16_lossy(&u),
        Err(Halt::Throw) => {
            let reason = cx.caught()?;
            sg_builtins::reject_promise(cx, promise, reason)?;
            return Ok(promise);
        }
        Err(halt) => return Err(halt),
    };
    let Some(state) = cx.host_state::<SgHostState>() else {
        let reason = make_type_error(cx, "dynamic import unavailable")?;
        sg_builtins::reject_promise(cx, promise, reason)?;
        return Ok(promise);
    };
    let modules = state.modules.clone();
    let realm = cx.vm().active_realm().index() as usize;
    let caller_origin = cx.vm().current_origin();

    enum Action {
        Ready(ModuleId, String),
        Failed(String, String),
        Wait,
    }

    let action = {
        let mut host = modules.borrow_mut();
        let referrer = caller_origin
            .as_ref()
            .map(|o| o.name.as_ref())
            .filter(|s| !s.is_empty());
        match host.resolve(realm, referrer, &spec_str) {
            Err(msg) => Action::Failed(String::new(), msg),
            Ok(url) => {
                let mut seen = HashSet::new();
                match host.graph_ready(realm, &url, &mut seen) {
                    Err(msg) => Action::Failed(url, msg),
                    Ok(true) => match host.modules.get(&(realm, url.clone())).map(|m| m.id) {
                        Some(id) => Action::Ready(id, url),
                        None => Action::Failed(url, "module not loaded".into()),
                    },
                    Ok(false) => {
                        host.request_if_new(realm, &url);
                        let pinned = cx.pin(promise);
                        host.dynamic_waiters.push(PendingImport {
                            realm,
                            specifier: spec_str.clone(),
                            url,
                            promise: pinned,
                            origin: caller_origin,
                        });
                        Action::Wait
                    }
                }
            }
        }
    };

    match action {
        Action::Wait => {}
        Action::Failed(url, msg) => {
            modules.borrow_mut().dynamic_failures.push(DynamicImportFailure {
                specifier: spec_str,
                url,
                reason: msg.clone(),
            });
            let reason = make_type_error(cx, &msg)?;
            sg_builtins::reject_promise(cx, promise, reason)?;
        }
        Action::Ready(id, url) => match ensure_evaluated(&modules, cx.vm(), id) {
            Ok(()) => {
                let ns = cx.module_namespace(id)?;
                sg_builtins::resolve_promise(cx, promise, ns)?;
            }
            Err(Halt::Throw) => {
                let reason = cx.caught()?;
                modules.borrow_mut().dynamic_failures.push(DynamicImportFailure {
                    specifier: spec_str,
                    url,
                    reason: "module evaluation threw".into(),
                });
                sg_builtins::reject_promise(cx, promise, reason)?;
            }
            Err(halt) => {
                let msg = format_halt(cx.vm(), halt);
                modules.borrow_mut().dynamic_failures.push(DynamicImportFailure {
                    specifier: spec_str,
                    url,
                    reason: msg.clone(),
                });
                let reason = make_type_error(cx, &msg)?;
                sg_builtins::reject_promise(cx, promise, reason)?;
            }
        },
    }
    Ok(promise)
}

/// Native helper for `JsRuntime::register_module_script_function(name)`.
pub(crate) fn sg_module_script<'s>(
    cx: &'s Scope<'_, HeapStore>,
    args: Args<'s>,
) -> Result<Local<'s>, Halt> {
    let Some(state) = cx.host_state::<SgHostState>() else {
        return Ok(cx.undefined());
    };
    if !cx.is_string(args.get(0)) {
        return Ok(cx.undefined());
    }
    let url = String::from_utf16_lossy(&cx.units(args.get(0)));
    let integrity = cx
        .is_string(args.get(1))
        .then(|| String::from_utf16_lossy(&cx.units(args.get(1))));
    let realm = cx.vm().active_realm().index() as usize;
    {
        let host = state.modules.borrow();
        let mut elems = host.rules.elements.borrow_mut();
        let list = elems.entry(url.clone()).or_default();
        if of_realm(list, &realm).is_none() {
            list.push((realm, integrity));
        }
        host.rules.record_source(&realm, &url);
    }
    cx.string(&format!("{ELEMENT_SRC}{url}"))
}

pub(crate) fn supply_and_settle(
    modules: &Rc<RefCell<SgModuleHost>>,
    vm: &Vm<HeapStore>,
    realm: usize,
    url: &str,
    outcome: Result<FetchedModule, String>,
) {
    modules.borrow_mut().record_supply(vm, realm, url, outcome);
    loop {
        enum Ready {
            Ok(PendingImport, ModuleId),
            Err(PendingImport, String),
        }
        let next = {
            let mut host = modules.borrow_mut();
            let mut found = None;
            for i in 0..host.dynamic_waiters.len() {
                if host.dynamic_waiters[i].realm != realm {
                    continue;
                }
                let mut seen = HashSet::new();
                let w_url = host.dynamic_waiters[i].url.clone();
                match host.graph_ready(realm, &w_url, &mut seen) {
                    Ok(false) => {}
                    Err(msg) => {
                        let w = host.dynamic_waiters.remove(i);
                        found = Some(Ready::Err(w, msg));
                        break;
                    }
                    Ok(true) => {
                        let w = host.dynamic_waiters.remove(i);
                        if let Some(id) = host.modules.get(&(realm, w.url.clone())).map(|m| m.id) {
                            found = Some(Ready::Ok(w, id));
                        } else {
                            found = Some(Ready::Err(w, "module not loaded".into()));
                        }
                        break;
                    }
                }
            }
            found
        };
        let Some(ready) = next else { break };
        match ready {
            Ready::Err(w, msg) => {
                modules.borrow_mut().dynamic_failures.push(DynamicImportFailure {
                    specifier: w.specifier,
                    url: w.url,
                    reason: msg.clone(),
                });
                let cx = vm.scope();
                if let (Ok(p), Ok(reason)) = (cx.pinned(w.promise), make_type_error(&cx, &msg)) {
                    let reject = || {
                        let _ = sg_builtins::reject_promise(&cx, p, reason);
                    };
                    match w.origin {
                        Some(origin) => vm.with_origin(origin, reject),
                        None => reject(),
                    }
                }
                vm.unpin(w.promise);
            }
            Ready::Ok(w, id) => {
                let eval = ensure_evaluated(modules, vm, id);
                let cx = vm.scope();
                if let Ok(p) = cx.pinned(w.promise) {
                    match eval {
                        Ok(()) => {
                            if let Ok(ns) = cx.module_namespace(id) {
                                let _ = sg_builtins::resolve_promise(&cx, p, ns);
                            }
                        }
                        Err(Halt::Throw) => {
                            if let Ok(reason) = cx.caught() {
                                modules.borrow_mut().dynamic_failures.push(DynamicImportFailure {
                                    specifier: w.specifier,
                                    url: w.url,
                                    reason: "module evaluation threw".into(),
                                });
                                let _ = sg_builtins::reject_promise(&cx, p, reason);
                            }
                        }
                        Err(halt) => {
                            let msg = format_halt(vm, halt);
                            modules.borrow_mut().dynamic_failures.push(DynamicImportFailure {
                                specifier: w.specifier,
                                url: w.url,
                                reason: msg.clone(),
                            });
                            if let Ok(reason) = make_type_error(&cx, &msg) {
                                let _ = sg_builtins::reject_promise(&cx, p, reason);
                            }
                        }
                    }
                }
                vm.unpin(w.promise);
            }
        }
    }
}

pub(crate) fn poll_module_entry(
    modules: &Rc<RefCell<SgModuleHost>>,
    vm: &Vm<HeapStore>,
    handle: &ModuleHandle,
    jobs: &super::JobBudget,
    deadline: &super::ExecutionDeadline,
) -> ModuleState {
    let key = (handle.1, handle.0.clone());
    let id = {
        let mut host = modules.borrow_mut();
        let id = match host.roots.get(&key) {
            Some(RootEntry::Done) => return ModuleState::Done,
            Some(RootEntry::Failed(e)) => return ModuleState::Failed(e.clone()),
            Some(RootEntry::Threw(e)) => return ModuleState::Threw(e.clone()),
            Some(RootEntry::Loading(id)) => *id,
            None => return ModuleState::Failed("unknown module handle".into()),
        };
        let mut seen = HashSet::new();
        match host.graph_ready(handle.1, &handle.0, &mut seen) {
            Ok(false) => return ModuleState::Loading,
            Err(e) => {
                host.roots.insert(key, RootEntry::Failed(e.clone()));
                return ModuleState::Failed(e);
            }
            Ok(true) => id,
        }
    };
    if let Err(halt) = vm.link(id) {
        let msg = format_halt(vm, halt);
        modules.borrow_mut().roots.insert(key, RootEntry::Failed(msg.clone()));
        return ModuleState::Failed(msg);
    }
    match vm.evaluate(id) {
        Ok(()) => {
            modules.borrow_mut().evaluated.insert(id);
            if let Err(msg) = jobs.drain(vm, deadline, false) {
                modules.borrow_mut().roots.insert(key, RootEntry::Threw(msg.clone()));
                return ModuleState::Threw(msg);
            }
            modules.borrow_mut().roots.insert(key, RootEntry::Done);
            ModuleState::Done
        }
        Err(halt) => {
            let msg = format_halt(vm, halt);
            modules.borrow_mut().roots.insert(key, RootEntry::Threw(msg.clone()));
            ModuleState::Threw(msg)
        }
    }
}

impl JsRuntime {
    pub fn set_module_base(&mut self, url: &str) {
        self.sg.modules.borrow_mut().set_base(url);
    }

    pub fn add_import_map(&mut self, text: &str) -> Result<Vec<String>, String> {
        let realm = self.sg.current_module_realm();
        self.sg.modules.borrow_mut().add_import_map(realm, text)
    }

    pub fn begin_module(&mut self, url: &str, source: &str) -> Result<ModuleHandle, String> {
        self.begin_module_served(url, url, source)
    }

    pub fn begin_module_served(&mut self, url: &str, served: &str, source: &str) -> Result<ModuleHandle, String> {
        self.sg.begin_module_served(url, served, source)
    }

    pub fn take_dynamic_import_failures(&mut self) -> Vec<DynamicImportFailure> {
        self.sg.modules.borrow_mut().dynamic_failures.drain(..).collect()
    }

    pub fn name_module(&mut self, url: &str, integrity: Option<&str>) {
        let realm = self.sg.current_module_realm();
        let host = self.sg.modules.borrow();
        if host.rules.asked.borrow().get(url).is_some_and(|list| list.contains(&realm)) {
            return;
        }
        let mut elems = host.rules.elements.borrow_mut();
        let list = elems.entry(url.to_owned()).or_default();
        if of_realm(list, &realm).is_none() {
            list.push((realm, integrity.map(str::to_owned)));
        }
    }

    pub fn module_integrity(&self, url: &str) -> Option<String> {
        let realm = self.sg.current_module_realm();
        self.sg.modules.borrow().integrity_for(realm, url)
    }

    pub fn register_module_script_function(&mut self, name: &str) -> Result<(), JsError> {
        #[cfg(feature = "tape")]
        crate::tape::note(|| crate::tape::Entry::Function { name: name.to_owned(), length: 2, kind: "runner" });
        self.sg.register_module_script(name)
    }

    pub fn take_module_requests(&mut self) -> Vec<WantedModule> {
        self.sg.modules.borrow().rules.requested.borrow_mut().drain(..).collect()
    }

    pub fn supply_module(&mut self, requested: impl Into<WantedModule>, outcome: Result<FetchedModule, String>) {
        let wanted = requested.into();
        self.sg.supply_module(&wanted, outcome);
    }

    pub fn poll_module(&mut self, handle: &ModuleHandle) -> ModuleState {
        self.sg.poll_module(handle)
    }
}
