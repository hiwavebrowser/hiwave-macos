//! The module host (Z phase, package C0): Boa's `ModuleLoader` wired to a
//! document.
//!
//! Boa asks its loader for each import and expects the answer through a
//! callback it may be handed later. This host uses that to stay out of the
//! network entirely: an import the graph asks for is **recorded**, not
//! fetched. The embedder (the engine) takes the recorded URLs, fetches them
//! under its own policy, and supplies each source back; Boa then carries on
//! loading the graph. Nothing here blocks, nothing here opens a connection.
//!
//! Identity is the URL, within a realm. A module map is a document's (HTML
//! §8.1.5.5: one per environment settings object), and a same-origin frame is
//! a realm of this runtime with its own document: each realm has its own map
//! (FRAME-MODULE-MAP). Within one realm the map is keyed by the URL a module
//! was *finally* served from, so two roots (or a redirect) that reach the same
//! file share one module and it is evaluated once; another realm that loads
//! the same URL parses and runs its own copy, as Chrome does. A specifier is
//! resolved against the importing module's URL; a bare specifier (`react`) is
//! refused as in a browser with no import map.
//!
//! A realm's document also has its own import maps and its own integrity rule for each URL
//! ([`WantedModule::integrity`]); an answer fetched under one rule goes only to imports under the same one.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use boa_engine::builtins::promise::PromiseState;
use boa_engine::module::{ModuleLoader, ModuleRequest, Referrer};
use boa_engine::object::builtins::JsPromise;
use boa_engine::realm::Realm;
use boa_engine::{js_string, Context, JsNativeError, JsObject, JsResult, JsValue, Module, Source};
use url::Url;

use crate::JsRuntime;

/// What starts the specifier of the `import()` that stands for a module script element's `src`: a URL, which no
/// import map changes ([`JsRuntime::register_module_script_function`]).
const ELEMENT_SRC: &str = "rk-module-src:";

/// A module the host must fetch.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WantedModule {
    pub url: String,
    /// The integrity metadata its body must match, if any.
    pub integrity: Option<String>,
}

impl From<&str> for WantedModule {
    fn from(url: &str) -> Self {
        Self { url: url.to_string(), integrity: None }
    }
}

impl From<&WantedModule> for WantedModule {
    fn from(wanted: &WantedModule) -> Self {
        wanted.clone()
    }
}

/// A URL with no integrity rule.
impl PartialEq<&str> for WantedModule {
    fn eq(&self, url: &&str) -> bool {
        self.integrity.is_none() && self.url == *url
    }
}

impl PartialEq<String> for WantedModule {
    fn eq(&self, url: &String) -> bool {
        *self == url.as_str()
    }
}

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
    /// The document's URL, the base for a root module's own imports when it
    /// has no path of its own.
    base: RefCell<Option<Url>>,
    /// Every module parsed so far, by the URL it was served from, one per
    /// realm (each realm's document has its own module map).
    pub(crate) modules: RefCell<HashMap<String, Vec<(Realm, Module)>>>,
    /// Imports waiting for their source.
    waiting: RefCell<Vec<Waiter>>,
    /// URLs the graph asked for that the host has not been told about yet,
    /// each once while it waits there. The host fetches a URL once for every
    /// realm that is waiting for it: [`JsRuntime::supply_module`] gives each
    /// of them its own module.
    requested: RefCell<Vec<WantedModule>>,
    /// Who asked first for each URL in `requested` (the importing script's or module's name), and whether by
    /// `import()`.
    importers: RefCell<HashMap<String, (Option<String>, bool)>>,
    /// The realms that have handed each URL to the host (a URL is asked for
    /// once per realm).
    asked: RefCell<HashMap<String, Vec<Realm>>>,
    /// Each realm's import maps, merged.
    import_maps: RefCell<Vec<(Realm, crate::import_map::ImportMap)>>,
    /// The `integrity` attribute of the first element that named each URL, per realm (`None`: it had none).
    elements: RefCell<HashMap<String, Vec<(Realm, Option<String>)>>>,
    /// The `src` URLs of inserted module scripts ([`ELEMENT_SRC`]).
    sources: RefCell<HashMap<String, Vec<(Realm, ())>>>,
    /// Why a URL has no module in a realm. It stays so, as in Chrome 148: the URL is not fetched again.
    failed: RefCell<HashMap<String, Vec<(Realm, String)>>>,
}

/// `realm`'s entry in a list kept per realm.
fn of_realm<'a, T>(list: &'a [(Realm, T)], realm: &Realm) -> Option<&'a T> {
    list.iter().find(|(r, _)| r == realm).map(|(_, value)| value)
}

impl HostModuleLoader {
    /// An element of `realm`'s document names the module `url` with this `integrity` attribute. The first to name
    /// a URL, element or import, decides for the document.
    fn named_by_element(&self, realm: &Realm, url: &str, integrity: Option<String>) {
        let asked = self.asked.borrow().get(url).is_some_and(|realms| realms.contains(realm));
        if asked || self.known(realm, url).is_some() {
            return;
        }
        let mut elements = self.elements.borrow_mut();
        let list = elements.entry(url.to_string()).or_default();
        if of_realm(list, realm).is_none() {
            list.push((realm.clone(), integrity));
        }
    }

    /// The integrity metadata `realm`'s document holds the module `url` to: the attribute of the element that
    /// named it, else its import map's.
    fn integrity_of(&self, realm: &Realm, url: &str) -> Option<String> {
        let elements = self.elements.borrow();
        let attribute = elements.get(url).and_then(|list| of_realm(list, realm)).cloned().flatten();
        attribute.or_else(|| of_realm(&self.import_maps.borrow(), realm)?.integrity(url).map(str::to_string))
    }

    /// Whether an inserted element of `realm`'s document has the `src` `url`.
    fn is_source(&self, realm: &Realm, url: &str) -> bool {
        self.sources.borrow().get(url).is_some_and(|list| of_realm(list, realm).is_some())
    }

    fn resolve(&self, realm: &Realm, specifier: &str, referrer: Option<&str>) -> Result<Url, String> {
        let document = self.base.borrow().clone();
        let referrer_url = referrer.and_then(|r| Url::parse(r).ok()).or_else(|| document.clone());
        let Some(referrer_url) = referrer_url else {
            // No base at all: only an absolute URL can be resolved.
            return Url::parse(specifier)
                .map_err(|_| format!("Failed to resolve module specifier '{specifier}': no base URL"));
        };
        // A relative specifier resolves against the importing module; the
        // import map (if any) decides everything else.
        let maps = self.import_maps.borrow();
        match of_realm(&maps, realm) {
            Some(map) => map.resolve(specifier, &referrer_url, &referrer_url),
            None => crate::import_map::ImportMap::default().resolve(specifier, &referrer_url, &referrer_url),
        }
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
        fn forget<T>(lists: &RefCell<HashMap<String, Vec<(Realm, T)>>>, realm: &Realm) {
            lists.borrow_mut().retain(|_, list| {
                list.retain(|(r, _)| r != realm);
                !list.is_empty()
            });
        }
        forget(&self.modules, realm);
        forget(&self.elements, realm);
        forget(&self.failed, realm);
        forget(&self.sources, realm);
        self.import_maps.borrow_mut().retain(|(r, _)| r != realm);
        self.asked.borrow_mut().retain(|_, list| {
            list.retain(|r| r != realm);
            !list.is_empty()
        });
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

fn path_string(path: Option<&Path>) -> Option<String> {
    path.map(|p| p.to_string_lossy().into_owned())
}

impl ModuleLoader for HostModuleLoader {
    async fn load_imported_module(
        self: Rc<Self>,
        referrer: Referrer,
        request: ModuleRequest,
        _context: &RefCell<&mut Context>,
    ) -> JsResult<Module> {
        let mut specifier = request.specifier().to_std_string_escaped();
        let referrer_url = path_string(referrer.path());
        let dynamic = boa_engine::module::in_dynamic_import();
        let realm = realm_of(&referrer);
        let source = specifier.strip_prefix(ELEMENT_SRC).filter(|url| self.is_source(&realm, url)).map(str::to_string);
        let resolved = match source {
            Some(url) => {
                specifier = url.clone();
                Ok(url)
            }
            None => self.resolve(&realm, &specifier, referrer_url.as_deref()).map(|url| url.to_string()),
        };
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
        let failed = self.failed.borrow().get(&url).and_then(|list| of_realm(list, &realm).cloned());
        if let Some(message) = failed {
            if dynamic {
                boa_engine::module::record_dynamic_import_failure(&specifier, &url, &message);
            }
            return Err(fetch_failed(&message).into());
        }
        let integrity = self.integrity_of(&realm, &url);
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.waiting.borrow_mut().push(Waiter {
            url: url.clone(),
            integrity: integrity.clone(),
            specifier: specifier.clone(),
            dynamic,
            realm: realm.clone(),
            sender: tx,
        });
        let first_for_realm = {
            let mut asked = self.asked.borrow_mut();
            let list = asked.entry(url.clone()).or_default();
            let first = !list.contains(&realm);
            if first {
                list.push(realm);
            }
            first
        };
        let wanted = WantedModule { url: url.clone(), integrity };
        if first_for_realm && !self.requested.borrow().contains(&wanted) {
            self.requested.borrow_mut().push(wanted);
            self.importers.borrow_mut().entry(url.clone()).or_insert((referrer_url.clone(), dynamic));
        }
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

/// A dynamic `import()` that rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicImportFailure {
    pub specifier: String,
    /// Resolved URL. Empty when the specifier itself could not be resolved.
    pub url: String,
    pub reason: String,
}

/// A module the embedder started (`JsRuntime::begin_module`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ModuleHandle(String, usize);

/// Where a started module is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModuleState {
    /// Waiting for imports the host has not supplied yet.
    Loading,
    /// Loaded and linked, evaluation not finished (a top-level `await`).
    Evaluating,
    /// Evaluated.
    Done,
    /// The graph could not be loaded or linked: a missing or malformed
    /// dependency, a bare specifier, a link error. No module code ran.
    Failed(String),
    /// The graph loaded and ran, and evaluation threw.
    Threw(String),
}

/// A module's source as the host fetched it.
#[derive(Debug, Clone)]
pub struct FetchedModule {
    /// Where it was finally served from, after redirects: what its imports resolve against.
    pub final_url: String,
    pub source: String,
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

impl ModuleHandle {
    fn key(&self) -> (usize, String) {
        (self.1, self.0.clone())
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
        *self.modules.loader.base.borrow_mut() = Url::parse(url).ok();
    }

    /// Register an import map (`<script type=importmap>`'s text) of the current realm's document. Returns the
    /// per-entry warnings; an unusable document is an error and changes
    /// nothing. Must come before the modules that need it are started: what is
    /// already resolved stays resolved.
    pub fn add_import_map(&mut self, text: &str) -> Result<Vec<String>, String> {
        let base = self
            .modules
            .loader
            .base
            .borrow()
            .clone()
            .ok_or_else(|| "no document URL to resolve the import map against".to_string())?;
        let (map, warnings) = crate::import_map::ImportMap::parse(text, &base)?;
        let realm = self.context.realm().clone();
        let mut maps = self.modules.loader.import_maps.borrow_mut();
        match maps.iter_mut().find(|(r, _)| *r == realm) {
            Some((_, earlier)) => earlier.merge(map),
            None => maps.push((realm, map)),
        }
        Ok(warnings)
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
        self.modules.loader.integrity_of(self.context.realm(), url)
    }

    /// Register `name` in the current realm: called with an inserted module script's `src` (a URL) and its
    /// `integrity` attribute (or null), it answers what to `import()` for it.
    pub fn register_module_script_function(&mut self, name: &str) -> Result<(), crate::JsError> {
        // Weak: the function is the realm's, and the loader holds realms.
        let loader = Rc::downgrade(&self.modules.loader);
        // SAFETY: the closure captures a weak reference to the loader and nothing the collector would trace.
        let native = unsafe {
            boa_engine::NativeFunction::from_closure(move |_this, args, context| {
                let text = |at: usize| args.get(at).and_then(JsValue::as_string).map(|s| s.to_std_string_escaped());
                let (Some(url), Some(loader)) = (text(0), loader.upgrade()) else { return Ok(JsValue::undefined()) };
                let realm = context.realm();
                loader.named_by_element(realm, &url, text(1));
                let mut sources = loader.sources.borrow_mut();
                let list = sources.entry(url.clone()).or_default();
                if of_realm(list, realm).is_none() {
                    list.push((realm.clone(), ()));
                }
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
        std::mem::take(&mut *self.modules.loader.requested.borrow_mut())
    }

    /// Who asked for a URL [`take_module_requests`](Self::take_module_requests) gave: the importer's name, and
    /// whether it was an `import()`. Answered once.
    pub fn module_importer(&mut self, url: &str) -> (Option<String>, bool) {
        self.modules.loader.importers.borrow_mut().remove(url).unwrap_or_default()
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
                        let mut failed = loader.failed.borrow_mut();
                        let list = failed.entry(waiter.url.clone()).or_default();
                        if of_realm(list, &realm).is_none() {
                            list.push((realm.clone(), message.clone()));
                        }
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
