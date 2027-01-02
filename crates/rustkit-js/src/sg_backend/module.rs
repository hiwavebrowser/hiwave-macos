//! ES module host for the Striped Gorilla (`sg`) backend, implementing the HTML module loading, import-map,
//! integrity, dynamic `import()`, and evaluation surface on `sg_bytecode::compile_module` and
//! `sg_vm::Vm::{add_module, link, evaluate}`.

use super::convert::{format_halt, Blobs};
use super::events::{describe_value, describe_value_up_to, error_frames, text_with_frames, SgDiag, Uncaught};
use super::host::SgHostState;
use super::program_cache::ModuleCache;
use crate::limits::{page_text, stop_text, ExecutionDeadline};
use crate::module_rules::{
    of_realm, BlobBody, DynamicImportFailure, FetchedModule, ModuleHandle, ModuleState, RealmModuleRules, WantedModule,
    ELEMENT_SRC,
};
use crate::{JsError, JsRuntime};
use sg_bytecode::{compile_module, CompileError};
use sg_store::HeapStore;
use sg_vm::{Args, ErrorKind, Halt, LoadedModule as LoadedCode, Local, ModuleId, Persistent, RealmId, Scope, ScriptOrigin, ThrowSite, Vm};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

#[derive(Default)]
pub(crate) struct SgModuleHost {
    pub(crate) rules: RealmModuleRules<usize>,
    /// Loaded modules by `(sg_realm_idx, canonical_url)`.
    modules: HashMap<(usize, String), LoadedModule>,
    /// Modules that are no modules: where one that does not parse was served from, or `None` for one with an import
    /// that names nothing. What went wrong is in `rules.failed`, as it is for a module that could not be fetched.
    refused: HashMap<(usize, String), Option<String>>,
    /// Roots whose evaluation has not ended.
    evaluating: Vec<Evaluating>,
    /// `import()`s of a module whose evaluation has not ended, or not begun because it was asked for by one that runs.
    awaited: Vec<Awaited>,
    /// Root handles started by `begin_module_served`, keyed by `(sg_realm_idx, url)`.
    roots: HashMap<(usize, String), RootEntry>,
    /// Modules currently waiting on missing dependencies.
    pending: Vec<(usize, String)>,
    /// Pending dynamic `import()` promises waiting for their module graph to finish loading.
    dynamic_waiters: Vec<PendingImport>,
    /// Failures recorded for dynamic imports.
    /// The last [`MAX_IMPORT_FAILURES`].
    dynamic_failures: VecDeque<DynamicImportFailure>,
    /// Realms waiting for each `(url, integrity)` request handed to the host.
    waiting_realms: HashMap<WantedModule, Vec<usize>>,
    cache: ModuleCache,
    blobs: Blobs,
    diag: Option<Rc<SgDiag>>,
}

struct Evaluating {
    key: (usize, String),
    realm: RealmId,
    id: ModuleId,
    /// The step that ran it is over.
    late: bool,
}

struct Awaited {
    import: PendingImport,
    id: ModuleId,
    begun: bool,
}

/// Why a graph cannot run: which of its modules failed, and how.
struct Broken {
    url: String,
    message: String,
    /// It never arrived, so what it says is not known.
    unfetched: bool,
}

struct PendingImport {
    realm: usize,
    realm_id: RealmId,
    specifier: String,
    url: String,
    promise: Persistent,
    origin: Option<ScriptOrigin>,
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
    Loading,
    Evaluating,
    Done,
    Failed(String),
    Threw(String),
}

impl SgModuleHost {
    pub(crate) fn with_blobs(blobs: Blobs, diag: Rc<SgDiag>) -> Self {
        SgModuleHost { blobs, diag: Some(diag), ..Self::default() }
    }

    pub(crate) fn drop_realm(&mut self, vm: &Vm<HeapStore>, realm: usize) {
        self.rules.forget_realm(&realm);
        self.modules.retain(|(r, _), _| *r != realm);
        self.roots.retain(|(r, _), _| *r != realm);
        self.pending.retain(|(r, _)| *r != realm);
        self.refused.retain(|(r, _), _| *r != realm);
        self.evaluating.retain(|root| root.key.0 != realm);
        self.awaited.retain(|w| {
            if w.import.realm == realm {
                vm.unpin(w.import.promise);
            }
            w.import.realm != realm
        });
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

    /// How many module sources were parsed.
    pub(crate) fn parses(&self) -> u64 {
        self.cache.parses
    }

    pub(crate) fn take_waiting_realms(&mut self, wanted: &WantedModule) -> Vec<usize> {
        self.waiting_realms.remove(wanted).unwrap_or_default()
    }

    pub(crate) fn unpin_all(&mut self, vm: &Vm<HeapStore>) {
        for w in self.dynamic_waiters.drain(..).chain(self.awaited.drain(..).map(|w| w.import)) {
            vm.unpin(w.promise);
        }
    }

    fn state(&self, key: &(usize, String)) -> ModuleState {
        match self.roots.get(key) {
            Some(RootEntry::Loading) => ModuleState::Loading,
            Some(RootEntry::Evaluating) => ModuleState::Evaluating,
            Some(RootEntry::Done) => ModuleState::Done,
            Some(RootEntry::Failed(e)) => ModuleState::Failed(e.clone()),
            Some(RootEntry::Threw(e)) => ModuleState::Threw(e.clone()),
            None => ModuleState::Failed("unknown module handle".into()),
        }
    }

    fn refuse(&mut self, realm: usize, url: &str, served: &str, error: LoadError) {
        let (served, message) = match error {
            LoadError::Syntax(message) => (Some(served.to_owned()), message),
            LoadError::Resolve(message) => (None, message),
        };
        self.refused.insert((realm, url.to_owned()), served);
        self.rules.failed.borrow_mut().entry(url.to_owned()).or_default().push((realm, message));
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

    fn compile(&mut self, vm: &Vm<HeapStore>, served: &str, source: &str) -> Result<LoadedCode, LoadError> {
        self.cache.parses += 1;
        let code = vm.compile_text(|stack| compile_module(source, stack)).map_err(|e| {
            LoadError::Syntax(match e {
                CompileError::Syntax(msg) => format!("SyntaxError: {msg}"),
                CompileError::TooDeep => "RangeError: Maximum call stack size exceeded".to_owned(),
                CompileError::TooLarge => "RangeError: Script too large".to_owned(),
                CompileError::Unsupported(what) => format!("Unsupported: {what}"),
            })
        })?;
        vm.load_module(code, served).map_err(|e| LoadError::Syntax(format!("module verification failed: {e:?}")))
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
        let code = match self.cache.get(url, served, source) {
            Some(code) => code,
            None => {
                let code = self.compile(vm, served, source)?;
                self.cache.insert(url, served, &code);
                code
            }
        };
        let id = vm
            .add_loaded_module(&code)
            .ok_or_else(|| LoadError::Syntax("module verification failed: None".to_owned()))?;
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
            let blob = self.blob_behind(realm, url);
            let wanted = WantedModule { url: url.to_owned(), integrity, blob };
            self.rules.requested.borrow_mut().push(wanted.clone());
            self.waiting_realms.entry(wanted).or_default().push(realm);
        }
    }

    fn blob_behind(&self, realm: usize, url: &str) -> Option<BlobBody> {
        let name = url.split('#').next().filter(|name| name.starts_with("blob:"))?;
        let store = self.blobs.borrow();
        // The store goes by the runtime's numbers of its realms, not the engine's.
        let realm = self.diag.as_ref().and_then(|diag| diag.realm_index_for_sg(u16::try_from(realm).ok()?))?;
        let record = store.get(realm, name)?;
        Some(BlobBody { bytes: record.bytes.clone(), mime: record.mime.clone() })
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

    fn broken(&self, realm: usize, url: &str, message: &str) -> Broken {
        let unfetched = !self.refused.contains_key(&(realm, url.to_owned()));
        Broken { url: url.to_owned(), message: message.to_owned(), unfetched }
    }

    fn graph_ready(&self, realm: usize, url: &str, seen: &mut HashSet<String>) -> Result<bool, Broken> {
        if !seen.insert(url.to_owned()) {
            return Ok(true);
        }
        if let Some(failed) = self.rules.failed.borrow().get(url).and_then(|l| of_realm(l, &realm)) {
            return Err(self.broken(realm, url, failed));
        }
        let Some(m) = self.modules.get(&(realm, url.to_owned())) else {
            return Ok(false);
        };
        if !m.missing.is_empty() {
            for (_, dep) in &m.missing {
                if let Some(failed) = self.rules.failed.borrow().get(dep).and_then(|l| of_realm(l, &realm)) {
                    return Err(self.broken(realm, dep, failed));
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
    ) -> Result<(), String> {
        let key = (realm, url.to_owned());
        if self.modules.contains_key(&key) && self.roots.contains_key(&key) {
            return Ok(());
        }
        match self.load_source(vm, realm, url, served, source) {
            Err(LoadError::Syntax(err)) => return Err(err),
            // `advance` finds it refused.
            Err(error) => self.refuse(realm, url, served, error),
            Ok(_) => {}
        }
        self.roots.insert(key, RootEntry::Loading);
        Ok(())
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
                Err(error) => self.refuse(realm, url, &fetched.final_url, error),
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

/// The exception for a message of the host's own, which begins with its kind unless it is a `TypeError`.
fn failure<'s>(cx: &'s Scope<'_, HeapStore>, message: &str) -> Result<Local<'s>, Halt> {
    let (kind, text) = match message.split_once(": ") {
        Some(("SyntaxError", text)) => (ErrorKind::Syntax, text),
        Some(("RangeError", text)) => (ErrorKind::Range, text),
        _ => (ErrorKind::Type, message),
    };
    let _ = cx.error(kind, text);
    cx.caught()
}

/// What an `import()` of the graph at `url` is rejected with when the graph cannot run. The page is not told how a fetch
/// failed (Chrome 148 has the same words); the log is.
fn import_failure<'s>(cx: &'s Scope<'_, HeapStore>, url: &str, message: &str, unfetched: bool) -> Result<Local<'s>, Halt> {
    if unfetched {
        return failure(cx, &format!("Failed to fetch dynamically imported module: {url}"));
    }
    failure(cx, message)
}

/// Links and evaluates a module up to its first `await`: how that ended, or `None` when it waits.
fn begin(vm: &Vm<HeapStore>, id: ModuleId) -> Option<Result<(), Halt>> {
    vm.module_outcome(id).or_else(|| match vm.link(id).and_then(|()| vm.start_evaluation(id)) {
        Ok(()) => vm.module_outcome(id),
        ended => Some(ended),
    })
}

/// Reports, in the entered realm, that a module cannot run. `served`: where the module is that does not parse, if one
/// does not. `announce`: the page hears of it (HTML's "report the exception"), as it does not of a failed fetch.
pub(crate) fn report_unrun(vm: &Vm<HeapStore>, diag: &SgDiag, served: Option<&str>, announce: bool, message: &str, deadline: &ExecutionDeadline) {
    let cx = vm.scope();
    let Ok(error) = failure(&cx, message) else { return };
    report_module_error(&cx, diag, error, served, announce, None, deadline);
}

fn report_module_error(
    cx: &Scope<'_, HeapStore>, diag: &SgDiag, error: Local, served: Option<&str>, announce: bool, late: Option<&str>, deadline: &ExecutionDeadline,
) {
    let site = served.map(|name| ThrowSite { origin: ScriptOrigin { name: Rc::from(name), withheld: Some(false) }, line: 0, column: 0 });
    let how = Uncaught { site: site.as_ref(), frames: &[], withheld: announce.then_some(false), module: late, is_module: true, deadline };
    diag.uncaught(cx, error, &how);
}

/// For [`Vm::set_module_stop`].
pub(crate) fn stopped_by_embedder(vm: &Vm<HeapStore>) -> bool {
    vm.host_state::<SgHostState>().is_some_and(|state| crate::limits::stopped_by_embedder(&state.deadline))
}

/// What ended a module that did not throw. Why one was interrupted was decided when it was.
fn format_module_halt(vm: &Vm<HeapStore>, id: ModuleId, halt: Halt) -> String {
    match vm.module_stopped_by_host(id) {
        Some(by_embedder) => stop_text(by_embedder).to_owned(),
        None => format_halt(vm, halt),
    }
}

/// Settles the promise an `import()` gave the page.
fn settle_import<'s>(
    cx: &'s Scope<'_, HeapStore>, modules: &Rc<RefCell<SgModuleHost>>, promise: Local<'s>, asked: (String, String), id: ModuleId, end: Result<(), Halt>,
) -> Result<(), Halt> {
    let (reason, text) = match end {
        Ok(()) => return sg_builtins::resolve_promise(cx, promise, cx.module_namespace(id)?),
        Err(Halt::Throw) => {
            let reason = cx.caught()?;
            (reason, describe_value_up_to(cx, reason, 2 * MAX_REASON_CHARS))
        }
        Err(halt) => {
            let text = format_module_halt(cx.vm(), id, halt);
            (failure(cx, &text)?, text)
        }
    };
    refuse_import(cx, modules, promise, asked, reason, text)
}

/// What is kept of failed `import()`s until the embedder takes it.
const MAX_IMPORT_FAILURES: usize = 256;
const MAX_REASON_CHARS: usize = 300;
const MAX_ADDRESS_CHARS: usize = 2048;

fn cut(text: String, chars: usize) -> String {
    match text.char_indices().nth(chars) {
        // A copy: a shortened `String` keeps its room.
        Some((end, _)) => text[..end].to_owned(),
        None => text,
    }
}

fn refuse_import(
    cx: &Scope<'_, HeapStore>, modules: &Rc<RefCell<SgModuleHost>>, promise: Local, (specifier, url): (String, String), reason: Local, text: String,
) -> Result<(), Halt> {
    let failure = DynamicImportFailure {
        specifier: cut(specifier, MAX_ADDRESS_CHARS),
        url: cut(url, MAX_ADDRESS_CHARS),
        reason: cut(text, MAX_REASON_CHARS),
    };
    let mut host = modules.borrow_mut();
    if host.dynamic_failures.len() >= MAX_IMPORT_FAILURES {
        host.dynamic_failures.pop_front();
    }
    host.dynamic_failures.push_back(failure);
    drop(host);
    sg_builtins::reject_promise(cx, promise, reason)
}

/// Settles an `import()` that had to wait, as the code that asked for it.
fn settle_pending(vm: &Vm<HeapStore>, w: PendingImport, settle: impl FnOnce(&Scope<'_, HeapStore>, Local, (String, String)) -> Result<(), Halt>) {
    vm.with_realm(w.realm_id, || {
        let cx = vm.scope();
        if let Ok(promise) = cx.pinned(w.promise) {
            let run = || {
                if let Err(Halt::Throw) = settle(&cx, promise, (w.specifier, w.url)) {
                    let _ = cx.caught();
                }
            };
            match w.origin {
                Some(origin) => vm.with_origin(origin, run),
                None => run(),
            }
        }
        vm.unpin(w.promise);
    });
}

/// Goes on with what waited for a module's evaluation: reports the roots that threw, settles `import()`s. Returns
/// whether there was any, for that can leave jobs.
pub(crate) fn settle(modules: &Rc<RefCell<SgModuleHost>>, vm: &Vm<HeapStore>, diag: &SgDiag, deadline: &ExecutionDeadline) -> bool {
    let mut any = false;
    // Taken out while they are gone through: what runs here can add to them.
    let roots = std::mem::take(&mut modules.borrow_mut().evaluating);
    let mut rest = Vec::new();
    for root in roots {
        let Some(end) = vm.module_outcome(root.id) else {
            rest.push(root);
            continue;
        };
        any = true;
        let entry = vm.with_realm(root.realm, || {
            let cx = vm.scope();
            match end {
                Ok(()) => RootEntry::Done,
                Err(Halt::Throw) => {
                    let Ok(error) = cx.caught() else { return RootEntry::Threw("Uncaught exception".into()) };
                    let text = text_with_frames(page_text(describe_value(&cx, error)), &error_frames(&cx, error, true, true).0);
                    report_module_error(&cx, diag, error, None, true, root.late.then_some(root.key.1.as_str()), deadline);
                    RootEntry::Threw(text)
                }
                Err(halt) => RootEntry::Threw(format_module_halt(vm, root.id, halt)),
            }
        });
        let mut host = modules.borrow_mut();
        if let Some(waiting) = host.roots.get_mut(&root.key).filter(|now| matches!(now, RootEntry::Evaluating)) {
            *waiting = entry;
        }
    }
    modules.borrow_mut().evaluating.extend(rest);

    let imports = std::mem::take(&mut modules.borrow_mut().awaited);
    let mut rest = Vec::new();
    for mut w in imports {
        let end = if w.begun {
            vm.module_outcome(w.id)
        } else if vm.is_evaluating() || deadline.hit.get() {
            None
        } else {
            w.begun = true;
            // Also when it waits: what it ran up to there can leave jobs, and `import()`s of its own.
            any = true;
            vm.with_realm(w.import.realm_id, || begin(vm, w.id))
        };
        let Some(end) = end else {
            rest.push(w);
            continue;
        };
        any = true;
        settle_pending(vm, w.import, |cx, promise, asked| settle_import(cx, modules, promise, asked, w.id, end));
    }
    let mut host = modules.borrow_mut();
    let added = std::mem::replace(&mut host.awaited, rest);
    host.awaited.extend(added);
    any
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
        let reason = failure(cx, "dynamic import unavailable")?;
        sg_builtins::reject_promise(cx, promise, reason)?;
        return Ok(promise);
    };
    let modules = state.modules.clone();
    let realm = cx.vm().active_realm().index() as usize;
    let caller_origin = cx.vm().current_origin();

    enum Action {
        Ready(ModuleId, String),
        Failed { url: String, message: String, unfetched: bool },
        Wait(String),
    }

    let pending = |url: String| PendingImport {
        realm,
        realm_id: cx.vm().active_realm(),
        specifier: spec_str.clone(),
        url,
        promise: cx.pin(promise),
        origin: caller_origin.clone(),
    };
    let action = {
        let mut host = modules.borrow_mut();
        let referrer = caller_origin
            .as_ref()
            .map(|o| o.name.as_ref())
            .filter(|s| !s.is_empty());
        match host.resolve(realm, referrer, &spec_str) {
            Err(message) => Action::Failed { url: String::new(), message, unfetched: false },
            Ok(url) => {
                let mut seen = HashSet::new();
                match host.graph_ready(realm, &url, &mut seen) {
                    Err(broken) => Action::Failed { url, message: broken.message, unfetched: broken.unfetched },
                    Ok(true) => match host.modules.get(&(realm, url.clone())).map(|m| m.id) {
                        Some(id) => Action::Ready(id, url),
                        None => Action::Failed { url, message: "module not loaded".into(), unfetched: false },
                    },
                    Ok(false) => {
                        host.request_if_new(realm, &url);
                        Action::Wait(url)
                    }
                }
            }
        }
    };

    match action {
        Action::Wait(url) => modules.borrow_mut().dynamic_waiters.push(pending(url)),
        Action::Failed { url, message, unfetched } => {
            let reason = import_failure(cx, &url, &message, unfetched)?;
            refuse_import(cx, &modules, promise, (spec_str, url), reason, message)?;
        }
        Action::Ready(id, url) => {
            // A module's code can ask for one that has to wait for it.
            let busy = cx.vm().is_evaluating();
            match if busy { cx.vm().module_outcome(id) } else { begin(cx.vm(), id) } {
                Some(end) => settle_import(cx, &modules, promise, (spec_str, url), id, end)?,
                None => modules.borrow_mut().awaited.push(Awaited { import: pending(url), id, begun: !busy }),
            }
        }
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
        let next = {
            let mut host = modules.borrow_mut();
            let found = host.dynamic_waiters.iter().enumerate().filter(|(_, w)| w.realm == realm).find_map(|(i, w)| {
                match host.graph_ready(realm, &w.url, &mut HashSet::new()) {
                    Ok(false) => None,
                    Err(broken) => Some((i, Err((broken.message, broken.unfetched)))),
                    Ok(true) => Some((i, host.modules.get(&(realm, w.url.clone())).map(|m| m.id).ok_or_else(|| ("module not loaded".to_owned(), false)))),
                }
            });
            found.map(|(i, ready)| (host.dynamic_waiters.remove(i), ready))
        };
        let Some((import, ready)) = next else { break };
        match ready {
            // The next `settle` begins it.
            Ok(id) => modules.borrow_mut().awaited.push(Awaited { import, id, begun: false }),
            Err((message, unfetched)) => settle_pending(vm, import, |cx, promise, asked| {
                let reason = import_failure(cx, &asked.1, &message, unfetched)?;
                refuse_import(cx, modules, promise, asked, reason, message)
            }),
        }
    }
}

/// Starts the evaluation of a root whose graph is complete, in the entered realm. Returns where it is when that needs
/// no job to run first; [`state_after`] says it otherwise.
pub(crate) fn advance(
    modules: &Rc<RefCell<SgModuleHost>>, vm: &Vm<HeapStore>, handle: &ModuleHandle, diag: &SgDiag, deadline: &ExecutionDeadline,
) -> Option<ModuleState> {
    let key = (handle.1, handle.0.clone());
    let ready = {
        let host = modules.borrow();
        match host.roots.get(&key) {
            Some(RootEntry::Loading) => {}
            Some(RootEntry::Evaluating) => return None,
            _ => return Some(host.state(&key)),
        }
        match host.graph_ready(handle.1, &handle.0, &mut HashSet::new()) {
            Ok(false) => return Some(ModuleState::Loading),
            Ok(true) => host.modules.get(&key).map(|m| m.id).ok_or_else(|| ("module not loaded".to_owned(), None)),
            Err(broken) => Err((broken.message, host.refused.get(&(handle.1, broken.url)).cloned())),
        }
    };
    let fail = |entry: RootEntry| {
        let mut host = modules.borrow_mut();
        host.roots.insert(key.clone(), entry);
        Some(host.state(&key))
    };
    let id = match ready {
        Ok(id) => id,
        Err((message, refused)) => {
            report_unrun(vm, diag, refused.as_ref().and_then(|served| served.as_deref()), refused.is_some(), &message, deadline);
            return fail(RootEntry::Failed(message));
        }
    };
    vm.clear_throw_site();
    if vm.module_outcome(id).is_none() {
        if let Err(halt) = vm.link(id) {
            let message = match halt {
                Halt::Throw => {
                    let cx = vm.scope();
                    let error = cx.caught().ok()?;
                    let served = modules.borrow().modules.get(&key).map(|m| m.served.clone());
                    report_module_error(&cx, diag, error, served.as_deref(), true, None, deadline);
                    describe_value(&cx, error)
                }
                halt => format_halt(vm, halt),
            };
            return fail(RootEntry::Failed(message));
        }
    }
    match begin(vm, id) {
        // The engine stopped it, or has something missing.
        Some(Err(halt)) if halt != Halt::Throw => fail(RootEntry::Threw(format_module_halt(vm, id, halt))),
        // What it threw is reported when its jobs have run.
        _ => {
            let mut host = modules.borrow_mut();
            host.evaluating.push(Evaluating { key: key.clone(), realm: vm.active_realm(), id, late: false });
            host.roots.insert(key, RootEntry::Evaluating);
            None
        }
    }
}

/// Where a root is after the jobs of the step that ran it. `stopped`: the engine cut those jobs short.
pub(crate) fn state_after(modules: &Rc<RefCell<SgModuleHost>>, handle: &ModuleHandle, stopped: Option<String>) -> ModuleState {
    let key = (handle.1, handle.0.clone());
    let mut host = modules.borrow_mut();
    if let Some(stopped) = stopped {
        host.roots.insert(key.clone(), RootEntry::Threw(stopped));
    }
    host.evaluating.iter_mut().filter(|root| root.key == key).for_each(|root| root.late = true);
    host.state(&key)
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
