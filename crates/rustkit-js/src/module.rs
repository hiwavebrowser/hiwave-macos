//! The module host (Z phase, package C0): Boa's `ModuleLoader` wired to a
//! document, delegating engine-agnostic HTML module rules to [`crate::module_rules`].
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use boa_engine::builtins::promise::PromiseState;
use boa_engine::module::{ModuleLoader, ModuleRequest, Referrer};
use boa_engine::object::builtins::JsPromise;
use boa_engine::realm::Realm;
use boa_engine::{js_string, Context, JsNativeError, JsObject, JsResult, JsValue, Module, Source};

use crate::module_rules::{
    of_realm, path_string, DynamicImportFailure, FetchedModule, ModuleHandle, ModuleState, RealmModuleRules,
    WantedModule, ELEMENT_SRC,
};
use crate::JsRuntime;

struct Waiter {
    url: String,
    /// The integrity rule of the realm for it.
    integrity: Option<String>,
    specifier: String,
    /// This wait came from a dynamic `import()`, not a static dependency.
    dynamic: bool,
    /// The realm that asked: the module it gets is that realm's.
    realm: Realm,
    sender: tokio::sync::oneshot::Sender<JsResult<Module>>,
}

/// Boa's `ModuleLoader` for a document. Interior-mutable and `Rc`-shared:
/// the context owns one reference, the runtime the other.
#[derive(Default)]
pub(crate) struct HostModuleLoader {
    /// Engine-agnostic per-realm resolution, import-map, integrity, failure, and request rules.
    rules: RealmModuleRules<Realm>,
    /// Every module parsed so far, by the URL it was served from, one per
    /// realm (each realm's document has its own module map).
    pub(crate) modules: RefCell<HashMap<String, Vec<(Realm, Module)>>>,
    /// Imports waiting for their source.
    waiting: RefCell<Vec<Waiter>>,
}

impl HostModuleLoader {
    fn named_by_element(&self, realm: &Realm, url: &str, integrity: Option<String>) {
        self.rules.named_by_element(realm, url, integrity, self.known(realm, url).is_some());
    }

    /// `realm`'s module for `url`, if it has parsed one.
    fn known(&self, realm: &Realm, url: &str) -> Option<Module> {
        self.modules.borrow().get(url).and_then(|list| of_realm(list, realm).cloned())
    }

    /// Record `module` as `realm`'s module for `url`.
    fn keep(&self, realm: &Realm, url: &str, module: Module) {
        let mut modules = self.modules.borrow_mut();
        let list = modules.entry(url.to_string()).or_default();
        match list.iter_mut().find(|(r, _)| r == realm) {
            Some(slot) => slot.1 = module,
            None => list.push((realm.clone(), module)),
        }
    }

    /// Forget everything of a realm that was dropped: its modules (they are
    /// its document's), what it asked for, its rules and its waits.
    fn forget_realm(&self, realm: &Realm) {
        self.modules.borrow_mut().retain(|_, list| {
            list.retain(|(r, _)| r != realm);
            !list.is_empty()
        });
        self.rules.forget_realm(realm);
        self.waiting.borrow_mut().retain(|w| &w.realm != realm);
    }
}

/// The realm an import is made for: the importing module's or script's, or
/// the realm itself for a dynamic `import()` with no script.
fn realm_of(referrer: &Referrer) -> Realm {
    match referrer {
        Referrer::Module(module) => module.realm().clone(),
        Referrer::Realm(realm) => realm.clone(),
        Referrer::Script(script) => script.realm().clone(),
    }
}

fn fetch_failed(message: &str) -> JsNativeError {
    JsNativeError::typ().with_message(format!("Failed to fetch dynamically imported module: {message}"))
}

impl ModuleLoader for HostModuleLoader {
    async fn load_imported_module(
        self: Rc<Self>,
        referrer: Referrer,
        request: ModuleRequest,
        _context: &RefCell<&mut Context>,
    ) -> JsResult<Module> {
        let raw_specifier = request.specifier().to_std_string_escaped();
        let referrer_url = path_string(referrer.path());
        let dynamic = boa_engine::module::in_dynamic_import();
        let realm = realm_of(&referrer);
        let (specifier, resolved) = self.rules.resolve_specifier(&realm, &raw_specifier, referrer_url.as_deref());
        let url = match resolved {
            Ok(url) => url,
            Err(message) => {
                if dynamic {
                    boa_engine::module::record_dynamic_import_failure(&specifier, "", &message);
                }
                return Err(JsNativeError::typ().with_message(message).into());
            }
        };
        // Already parsed in this realm: the same module, every time.
        if let Some(module) = self.known(&realm, &url) {
            return Ok(module);
        }
        if let Some(message) = self.rules.failure_for(&realm, &url) {
            if dynamic {
                boa_engine::module::record_dynamic_import_failure(&specifier, &url, &message);
            }
            return Err(fetch_failed(&message).into());
        }
        let integrity = self.rules.integrity_of(&realm, &url);
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.waiting.borrow_mut().push(Waiter {
            url: url.clone(),
            integrity: integrity.clone(),
            specifier: specifier.clone(),
            dynamic,
            realm: realm.clone(),
            sender: tx,
        });
        self.rules.note_request(realm, url.clone(), integrity);
        match rx.await {
            Ok(res) => res,
            Err(_) => {
                if dynamic {
                    boa_engine::module::record_dynamic_import_failure(&specifier, &url, "Module fetch cancelled");
                }
                Err(JsNativeError::typ()
                    .with_message("Module fetch cancelled")
                    .into())
            }
        }
    }

    fn init_import_meta(self: Rc<Self>, import_meta: &JsObject, module: &Module, context: &mut Context) {
        if let Some(url) = path_string(module.path()) {
            let _ = import_meta.set(js_string!("url"), js_string!(url.as_str()), false, context);
        }
    }
}

pub(crate) struct ModuleEntry {
    module: Module,
    load: JsPromise,
    evaluation: Option<JsPromise>,
    failed: Option<String>,
    /// A poll answered `Evaluating` (a top-level `await`) and the outcome
    /// has not been taken since (see [`JsRuntime::take_error_reports`]).
    awaiting: bool,
    /// Its evaluation's outcome has been reported.
    settled: bool,
}

#[derive(Default)]
pub(crate) struct ModuleHost {
    pub(crate) loader: Rc<HostModuleLoader>,
    /// The roots the embedder started, by (realm index, URL).
    pub(crate) entries: HashMap<(usize, String), ModuleEntry>,
}

impl ModuleHost {
    pub(crate) fn loader(&self) -> Rc<HostModuleLoader> {
        self.loader.clone()
    }

    /// A realm was dropped: forget its module map and its roots.
    pub(crate) fn forget_realm(&mut self, index: usize, realm: &Realm) {
        self.loader.forget_realm(realm);
        self.entries.retain(|(r, _), _| *r != index);
    }
}

/// The engine's own promise (a module root's load or evaluation): mark it handled
/// (`[[PromiseIsHandled]]`, HTML's "mark as handled"), so a rejection of it is never an unhandled
/// one; its failure is reported as the module's error. No reaction, no derived promise, no page
/// code (a `catch` read the page's `constructor` and `@@species`, #1572 R1). Nothing outside the
/// heap holds it: a list of these promises kept every frame that ran a module script alive
/// (REALM-RETAINED).
pub(crate) fn mark_engine_owned(promise: &JsPromise, context: &mut Context) {
    promise.mark_as_handled(context);
}

fn describe(error: &boa_engine::JsError, context: &mut Context) -> String {
    match error.try_native(context) {
        Ok(native) => native.to_string(),
        Err(_) => crate::describe::error_text(error, context),
    }
}

fn describe_value(value: &JsValue, context: &mut Context) -> String {
    let error = boa_engine::JsError::from_opaque(value.clone());
    describe(&error, context)
}

impl JsRuntime {
    /// The document's URL: the base for resolving a root module's imports.
    pub fn set_module_base(&mut self, url: &str) {
        self.modules.loader.rules.set_base(url);
    }

    /// Register an import map (`<script type=importmap>`'s text) of the current realm's document. Returns the
    /// per-entry warnings; an unusable document is an error and changes
    /// nothing. Must come before the modules that need it are started: what is
    /// already resolved stays resolved.
    pub fn add_import_map(&mut self, text: &str) -> Result<Vec<String>, String> {
        self.modules.loader.rules.add_import_map(self.context.realm().clone(), text)
    }

    /// Parse `source` as the module served from `url` and start loading its
    /// graph. A syntax error is returned here, before any import is asked
    /// for. Starting a URL that is already started in the current realm
    /// returns its handle: a realm's module map has one entry per URL, so a
    /// module is never evaluated twice in one realm. Another realm (a frame's
    /// document) that starts the same URL gets its own module.
    pub fn begin_module(&mut self, url: &str, source: &str) -> Result<ModuleHandle, String> {
        self.begin_module_served(url, url, source)
    }

    /// [`Self::begin_module`] for a module asked for as `url` whose redirects ended at `served`: its imports and
    /// `import.meta.url` are of `served`, and it is the module of `url` alone, as in Chrome 148.
    pub fn begin_module_served(&mut self, url: &str, served: &str, source: &str) -> Result<ModuleHandle, String> {
        let handle = ModuleHandle(url.to_string(), self.current_realm.0);
        if self.modules.entries.contains_key(&handle.key()) {
            return Ok(handle);
        }
        let realm = self.context.realm().clone();
        let existing = self.modules.loader.known(&realm, url);
        let module = match existing {
            Some(module) => module,
            None => {
                self.diag.know_path(served);
                self.sources.remember(served, source);
                let path = Path::new(served);
                // Compiled carrying what was registered for it.
                let _detail = boa_engine::vm::ErrorDetailScope::enter(self.page_detail(served));
                let parsed = Module::parse(Source::from_bytes(source).with_path(path), None, &mut self.context);
                match parsed {
                    Ok(module) => module,
                    Err(e) => {
                        self.report_error_of(served, &e);
                        return Err(describe(&e, &mut self.context));
                    }
                }
            }
        };
        self.modules.loader.keep(&realm, url, module.clone());
        let load = module.load(&mut self.context);
        // The engine's promise, not the page's: a failure is the module's
        // error, never an unhandled rejection.
        mark_engine_owned(&load, &mut self.context);
        let _ = self.context.run_jobs();
        self.consume_interrupt();
        self.modules.entries.insert(
            handle.key(),
            ModuleEntry {
                module,
                load,
                evaluation: None,
                failed: None,
                awaiting: false,
                settled: false,
            },
        );
        Ok(handle)
    }

    /// Dynamic `import()` calls that rejected since the last call: the
    /// specifier, the resolved URL (empty when it did not resolve), and why.
    pub fn take_dynamic_import_failures(&mut self) -> Vec<DynamicImportFailure> {
        boa_engine::module::take_dynamic_import_failures()
            .into_iter()
            .map(|failure| DynamicImportFailure {
                specifier: failure.specifier,
                url: failure.url,
                reason: failure.reason,
            })
            .collect()
    }

    /// An element of the current realm's markup names the module `url`, with this `integrity` attribute (`None`:
    /// it has none). In document order, before any of the document's modules is started: the first counts.
    pub fn name_module(&mut self, url: &str, integrity: Option<&str>) {
        self.modules.loader.named_by_element(self.context.realm(), url, integrity.map(str::to_string));
    }

    /// The integrity metadata the current realm's document holds the module at `url` to.
    pub fn module_integrity(&self, url: &str) -> Option<String> {
        self.modules.loader.rules.integrity_of(self.context.realm(), url)
    }

    /// Register `name` in the current realm: called with an inserted module script's `src` (a URL) and its
    /// `integrity` attribute (or null), it answers what to `import()` for it.
    pub fn register_module_script_function(&mut self, name: &str) -> Result<(), crate::JsError> {
        #[cfg(feature = "tape")]
        crate::tape::note(|| crate::tape::Entry::Function { name: name.to_owned(), length: 2, kind: "runner" });
        // Weak: the function is the realm's, and the loader holds realms.
        let loader = Rc::downgrade(&self.modules.loader);
        // SAFETY: the closure captures a weak reference to the loader and nothing the collector would trace.
        let native = unsafe {
            boa_engine::NativeFunction::from_closure(move |_this, args, context| {
                let text = |at: usize| args.get(at).and_then(JsValue::as_string).map(|s| s.to_std_string_escaped());
                let (Some(url), Some(loader)) = (text(0), loader.upgrade()) else { return Ok(JsValue::undefined()) };
                let realm = context.realm();
                loader.named_by_element(realm, &url, text(1));
                loader.rules.record_source(realm, &url);
                Ok(boa_engine::JsString::from(format!("{ELEMENT_SRC}{url}")).into())
            })
        };
        self.context
            .register_global_callable(boa_engine::JsString::from(name), 2, native)
            .map_err(|e| crate::JsError::ExecutionError(e.to_string()))
    }

    /// What the graph has asked for since the last call, each at most
    /// once, in the order Boa asked.
    pub fn take_module_requests(&mut self) -> Vec<WantedModule> {
        self.modules.loader.rules.take_requests()
    }

    /// Give the host's answer for `requested`: its source, or why there is
    /// none. Every import waiting for that URL under the same integrity rule
    /// continues (or fails).
    pub fn supply_module(&mut self, requested: impl Into<WantedModule>, outcome: Result<FetchedModule, String>) {
        let wanted: WantedModule = requested.into();
        let requested = wanted.url.as_str();
        let loader = self.modules.loader.clone();
        // Not imports of the URL its redirects ended at: that is another module.
        let answers = |w: &Waiter| w.integrity == wanted.integrity && w.url == requested;
        if let Ok(fetched) = &outcome {
            self.diag.know_path(&fetched.final_url);
            self.sources.remember(&fetched.final_url, &fetched.source);
            if fetched.final_url != requested {
                self.sources.remember(requested, &fetched.source);
            }
        }
        // Each realm waiting for it gets its own module (its document's map),
        // in the order the realms first asked.
        let mut realms: Vec<Realm> = Vec::new();
        for waiter in loader.waiting.borrow().iter().filter(|w| answers(w)) {
            if !realms.contains(&waiter.realm) {
                realms.push(waiter.realm.clone());
            }
        }
        for realm in realms {
            let module = match &outcome {
                Err(message) => Err(message.clone()),
                Ok(fetched) => self.module_in(&realm, &wanted, fetched),
            };
            // Wake everything of this realm waiting for it, in the order
            // they asked.
            let waiters: Vec<Waiter> = {
                let mut waiting = loader.waiting.borrow_mut();
                let (ready, rest): (Vec<Waiter>, Vec<Waiter>) =
                    std::mem::take(&mut *waiting).into_iter().partition(|w| w.realm == realm && answers(w));
                *waiting = rest;
                ready
            };
            for waiter in waiters {
                match &module {
                    Ok(module) => {
                        let _ = waiter.sender.send(Ok(module.clone()));
                    }
                    Err(message) => {
                        if waiter.dynamic {
                            boa_engine::module::record_dynamic_import_failure(&waiter.specifier, &waiter.url, message);
                        }
                        loader.rules.record_failure(&realm, &waiter.url, message);
                        let _ = waiter.sender.send(Err(fetch_failed(message).into()));
                    }
                }
            }
        }
        let _ = self.context.run_jobs();
    }

    /// `realm`'s module for `fetched`: the one it parsed already, or the
    /// source parsed now in that realm. Both the asked-for URL and the final
    /// one name it in that realm's map.
    fn module_in(&mut self, realm: &Realm, wanted: &WantedModule, fetched: &FetchedModule) -> Result<Module, String> {
        // A tag may have started it since it was asked for.
        if let Some(module) = self.modules.loader.known(realm, &wanted.url) {
            return Ok(module);
        }
        let Some(index) = self.realms.iter().position(|r| r.as_ref() == Some(realm)) else {
            return Err("the realm was dropped".to_string());
        };
        let outer = self.enter_realm(crate::RealmId(index));
        let parsed = {
            let path = Path::new(fetched.final_url.as_str());
            let _detail = boa_engine::vm::ErrorDetailScope::enter(self.page_detail(&fetched.final_url));
            Module::parse(Source::from_bytes(fetched.source.as_str()).with_path(path), None, &mut self.context)
                .map_err(|e| describe(&e, &mut self.context))
        };
        self.enter_realm(outer);
        let module = parsed?;
        self.modules.loader.keep(realm, &wanted.url, module.clone());
        Ok(module)
    }

    /// Advance a started module as far as it can go and say where it is:
    /// once its graph is loaded it is linked and evaluated.
    pub fn poll_module(&mut self, handle: &ModuleHandle) -> ModuleState {
        let _ = self.context.run_jobs();
        self.consume_interrupt();
        let Some(entry) = self.modules.entries.get_mut(&handle.key()) else {
            return ModuleState::Failed("unknown module".into());
        };
        if let Some(message) = &entry.failed {
            return ModuleState::Failed(message.clone());
        }
        if entry.evaluation.is_none() {
            match entry.load.state() {
                PromiseState::Pending => return ModuleState::Loading,
                PromiseState::Rejected(reason) => {
                    let load = entry.load.clone();
                    self.report_rejection(&load, &reason);
                    let message = describe_value(&reason, &mut self.context);
                    if let Some(entry) = self.modules.entries.get_mut(&handle.key()) {
                        entry.failed = Some(message.clone());
                    }
                    return ModuleState::Failed(message);
                }
                PromiseState::Fulfilled(_) => {}
            }
            let module = entry.module.clone();
            if let Err(e) = module.link(&mut self.context) {
                self.report_error_of(&handle.0, &e);
                let message = describe(&e, &mut self.context);
                if let Some(entry) = self.modules.entries.get_mut(&handle.key()) {
                    entry.failed = Some(message.clone());
                }
                return ModuleState::Failed(message);
            }
            self.context.reset_recursion_max();
            let evaluation = match module.evaluate(&mut self.context) {
                Ok(p) => {
                    mark_engine_owned(&p, &mut self.context);
                    p
                }
                Err(e) => {
                    self.report_error_of(&handle.0, &e);
                    let message = describe(&e, &mut self.context);
                    if let Some(entry) = self.modules.entries.get_mut(&handle.key()) {
                        entry.failed = Some(message.clone());
                    }
                    return ModuleState::Failed(message);
                }
            };
            let _ = self.context.run_jobs();
            self.consume_interrupt();
            if let Some(entry) = self.modules.entries.get_mut(&handle.key()) {
                entry.evaluation = Some(evaluation);
            }
        }
        let evaluation = match self.modules.entries.get(&handle.key()).and_then(|e| e.evaluation.clone()) {
            Some(p) => p,
            None => return ModuleState::Loading,
        };
        let state = evaluation.state();
        // The outcome is reported once, here or as a late module error.
        let pending = matches!(state, PromiseState::Pending);
        let mut first_outcome = false;
        if let Some(entry) = self.modules.entries.get_mut(&handle.key()) {
            entry.awaiting = pending;
            first_outcome = !pending && !entry.settled;
            entry.settled |= !pending;
        }
        match state {
            PromiseState::Pending => ModuleState::Evaluating,
            PromiseState::Fulfilled(_) => ModuleState::Done,
            PromiseState::Rejected(reason) => {
                if first_outcome {
                    self.report_rejection(&evaluation, &reason);
                }
                ModuleState::Threw(self.thrown_text(&reason))
            }
        }
    }

    /// What the module at `url` is compiled as: what was registered for it.
    fn page_detail(&self, url: &str) -> boa_engine::vm::ErrorDetail {
        if self.diag.compiles_withheld(url, self.current_realm.0) {
            boa_engine::vm::ErrorDetail::Withheld
        } else {
            boa_engine::vm::ErrorDetail::Full
        }
    }

    /// A module's error before it ran (it does not parse or link),
    /// reported once: the module `url`'s own, as registered.
    fn report_error_of(&mut self, url: &str, error: &boa_engine::JsError) {
        self.uncaught_error(error, true, Some(url));
    }

    /// The reason a module's promise was rejected with, reported once.
    /// What the page is told is the answer of the code that rejected it
    /// (the promise keeps it); with none, the page hears nothing.
    fn report_rejection(&mut self, promise: &boa_engine::object::builtins::JsPromise, value: &JsValue) {
        let withheld = JsObject::from(promise.clone())
            .downcast_ref::<boa_engine::builtins::promise::Promise>()
            .and_then(|promise| promise.rejection_detail_withheld());
        self.uncaught_error_or(&boa_engine::JsError::from_opaque(value.clone()), true, withheld);
    }

    /// A module evaluation's rejection as the module's error text, the
    /// engine's own record of the stack after the message, as Boa's text
    /// for a classic script's error has it (read through the realm's
    /// getter: no page code runs).
    fn thrown_text(&mut self, reason: &JsValue) -> String {
        let mut message = describe_value(reason, &mut self.context);
        let getter = self.diag.stack_getter.borrow().clone();
        if let (_, Some(stack)) = crate::describe::error_report(reason, getter.as_ref(), &mut self.context) {
            message.push('\n');
            message.push_str(stack.trim_end());
        }
        message
    }

    /// The modules a poll left `Evaluating` (a top-level `await` still
    /// waiting) whose evaluation has since thrown: `(module URL, reason)`,
    /// each once, by URL. A browser reports such an error as the module's
    /// uncaught error. Modules that finished cleanly stop being watched.
    pub(crate) fn take_late_module_rejections(&mut self) -> Vec<(String, JsValue)> {
        let mut settled = Vec::new();
        for ((_, url), entry) in self.modules.entries.iter_mut() {
            if !entry.awaiting {
                continue;
            }
            match entry.evaluation.as_ref().map(JsPromise::state) {
                Some(PromiseState::Pending) => {}
                Some(PromiseState::Rejected(reason)) => {
                    entry.awaiting = false;
                    entry.settled = true;
                    settled.push((url.clone(), reason));
                }
                _ => {
                    entry.awaiting = false;
                    entry.settled = true;
                }
            }
        }
        settled.sort_by(|a, b| a.0.cmp(&b.0));
        settled
    }
}
