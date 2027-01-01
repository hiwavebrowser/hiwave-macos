//! # RustKit JS
//!
//! JavaScript engine integration for the RustKit browser engine.
//!
//! ## Design Goals
//!
//! 1. **Engine abstraction**: Run JavaScript with Striped Gorilla
//! 2. **Web API compatibility**: console, setTimeout, etc.
//! 3. **Safe interop**: Controlled boundary between Rust and JS
//! 4. **Async support**: Event loop integration

mod stats;
pub mod control;
mod sg_backend;
#[cfg(feature = "tape")]
#[doc(hidden)]
pub mod tape;
mod error_names;
mod import_map;
mod limits;
mod module_rules;
mod types;

pub use stats::*;
pub use control::{mono_us, ThreadStamp, ViewControl, Watchdog};
pub use error_names::{standard_name, STANDARD_ERROR_NAMES};
pub use import_map::ImportMap;
pub use limits::{
    diag_job, diag_nav, diag_turn, engine_limit, native_stack_budget_for, outside_script_us,
    reentry_stack_used, set_diag_job, set_diag_nav, set_diag_turn, set_thread_native_stack_budget, DiagJob, DiagTurn,
    EngineLimit,
};
pub use module_rules::{DynamicImportFailure, FetchedModule, ModuleHandle, ModuleState, WantedModule};
pub use types::{
    spawn_script_thread, ConsoleHandler, ConsoleLive, ConsoleStacks, ErrorReport, GcWork, GroupFunction,
    HandleFunction, HandleGroup, HostFunction, HostFunctionWithCaller, HostFunctionWithStack, JsError,
    JsRuntimeConfig, JsValue, KeptFunction, LogLevel, RealmId, ScriptFrame, ScriptPosition, TimerCallback, TimerId,
    DEFAULT_MAX_JOB_ITERATIONS, SCRIPT_THREAD_STACK_SIZE,
};
pub use sg_backend::PixelSlot;
mod host_calls;
pub use host_calls::{
    host_call_exclude, host_call_rows, host_call_rows_since, host_call_totals, set_host_call_timing, HostCallRow,
    HostCallTotals,
};
mod source_context;
#[cfg(test)]
mod module_tests;
#[cfg(test)]
mod wasm_tests;

use limits::OUTSIDE_SCRIPT_US;
use limits::ExecutionDeadline;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::{debug, info, trace};
use types::{next_runtime_id, PendingTimer};

/// JavaScript runtime that wraps the underlying engine.
pub struct JsRuntime {
    /// Striped Gorilla backend.
    sg: sg_backend::SgRuntime,
    /// This runtime's own, in every handle it gives out.
    id: u64,
    /// The realm evaluation and host-function registration act in.
    current_realm: RealmId,
    config: JsRuntimeConfig,
    /// The microtask job cap while a watchdog turn is open (H19c): a drain that the budget
    /// interrupt bounds may run this many jobs. 0 = no raise: the config's cap holds always.
    armed_job_cap: u64,
    /// The loop limit outside a watchdog turn, and in one.
    loop_limit: (u64, u64),
    console_handler: Option<Arc<ConsoleHandler>>,
    console_shape_handler: Option<Arc<ConsoleHandler>>,
    /// [`set_console_live`](Self::set_console_live)'s predicate, kept so the
    /// live delivery is rebuilt whenever a handler is set.
    console_live: Option<Arc<ConsoleLive>>,
    timers: Arc<Mutex<HashMap<TimerId, PendingTimer>>>,
    globals: HashMap<String, JsValue>,
    deadline: std::rc::Rc<ExecutionDeadline>,
    /// SYNC-XHR: the embedder's handler for a synchronous network request
    /// (`__rk.netSync`), by realm.
    sync_net: SyncNet,
    /// DIALOGS: the embedder's handler for an alert, confirm or prompt
    /// (`__rk.modal`), shared by every realm of this runtime.
    modal: Modal,
    /// Page script text, only while an embedder has asked to quote it in
    /// an error log. See [`JsRuntime::set_capture_script_sources`].
    sources: source_context::ScriptSources,
    /// A test's view of every source handed to the engine (`tap_sources`).
    source_tap: Option<std::rc::Rc<dyn Fn(&str)>>,
    /// See [`JsRuntime::set_script_filter`].
    script_filter: ScriptFilter,
}

#[cfg(feature = "script-phase-tracing")]
fn script_phase<T>(phase: &'static str, bytes: usize, run: impl FnOnce() -> T) -> T {
    if !tracing::enabled!(target: "rustkit_js::script_phases", tracing::Level::DEBUG) {
        return run();
    }
    let start = std::time::Instant::now();
    let result = run();
    tracing::debug!(target: "rustkit_js::script_phases", phase, bytes,
        elapsed_us = start.elapsed().as_micros() as u64);
    result
}

/// What is behind the blob URLs one document may read ([`JsRuntime::blob_urls`]). It answers without the runtime, so also
/// while that runs script.
#[derive(Clone)]
pub struct BlobUrls {
    blobs: sg_backend::convert::Blobs,
    realm: usize,
}

impl BlobUrls {
    /// Whether something is behind `url` (its fragment is not part of the name).
    pub fn has(&self, url: &str) -> bool {
        {
            self.blobs.borrow().get(self.realm, url.split('#').next().unwrap_or(url)).is_some()
        }
    }

    /// The bytes behind `url` and the Blob's type.
    pub fn record(&self, url: &str) -> Option<(Vec<u8>, String)> {
        {
            let store = self.blobs.borrow();
            let record = store.get(self.realm, url.split('#').next().unwrap_or(url))?;
            Some((record.bytes.clone(), record.mime.clone()))
        }
    }
}

impl JsRuntime {
    /// Create a new JavaScript runtime.
    pub fn new() -> Result<Self, JsError> {
        Self::with_config(JsRuntimeConfig::default())
    }

    /// Create a new JavaScript runtime with configuration.
    pub fn with_config(config: JsRuntimeConfig) -> Result<Self, JsError> {
        info!("Initializing JavaScript runtime");

        // STR-10: running out of frames is a RangeError the page can catch, as in Chrome.
        // A stop runs the `finally` blocks it unwinds through, for the stop
        // grace: a scheduler that posts its next task from a `finally` (as
        // React's does) is otherwise left believing a task is still running,
        // and the page never runs another (2026-10-22).
        let sync_net = SyncNet::default();
        let modal = Modal::default();
        let script_filter = ScriptFilter::default();
        let deadline: std::rc::Rc<ExecutionDeadline> = std::rc::Rc::default();
        let id = next_runtime_id();
        let sg = sg_backend::SgRuntime::new(deadline.clone(), sync_net.clone(), modal.clone(), script_filter.clone(), id, &config)?;
        let mut runtime = Self {
            sg,
            id,
            current_realm: RealmId::of(id, 0),
            config,
            armed_job_cap: 0,
            loop_limit: (u64::MAX, u64::MAX),
            console_handler: None,
            console_shape_handler: None,
            console_live: None,
            timers: Arc::new(Mutex::new(HashMap::new())),
            globals: HashMap::new(),
            deadline,
            sync_net,
            modal,
            sources: source_context::ScriptSources::default(),
            source_tap: None,
            script_filter,
        };

        // Set up built-in APIs
        runtime.setup_console()?;

        debug!("JavaScript runtime initialized");
        Ok(runtime)
    }

    /// Make a new realm in this runtime: a fresh global object with the
    /// language's own globals and this runtime's `console`. Everything the
    /// embedder installs per page (host functions, its scripts) it installs
    /// again while the realm is entered.
    pub fn create_realm(&mut self) -> Result<RealmId, JsError> {
        return self.sg.create_realm();
    }

    /// The realm this runtime was created with.
    pub fn main_realm(&self) -> RealmId {
        RealmId::of(self.id, 0)
    }

    /// Make `realm` the one evaluation and host-function registration act
    /// in, and return the one that was. While a dropped realm or one of
    /// another runtime is entered, nothing runs and nothing is kept for it:
    /// a call that can fail is an error, the others do nothing.
    /// Only between evaluations: a script that is
    /// running keeps the realm it was started in.
    pub fn enter_realm(&mut self, realm: RealmId) -> RealmId {
        self.sg.enter_realm(realm.within(self.id));
        std::mem::replace(&mut self.current_realm, realm)
    }

    /// The realm entered is one that was dropped: nothing may run in it,
    /// and nothing of another realm may stand in for it.
    fn realm_gone(&self) -> Result<(), JsError> {
        self.sg.realm_gone()?;
        Ok(())
    }

    /// The realm evaluation acts in now.
    pub fn current_realm(&self) -> RealmId {
        self.current_realm
    }

    /// Define `name` on `holder`'s global object as `target`'s global
    /// object: how one document reaches another's `window` (a frame's
    /// `contentWindow`, a child's `parent`).
    pub fn expose_realm_global(&mut self, holder: RealmId, name: &str, target: RealmId) -> Result<(), JsError> {
        return self.sg.expose_realm_global(holder.within(self.id), name, target.within(self.id));
    }

    /// Forget a realm this runtime made (never the main one, never the
    /// current one). Objects of it that other realms still hold stay alive
    /// and usable, as any object does; nothing can be evaluated in it again.
    pub fn drop_realm(&mut self, realm: RealmId) -> bool {
        let index = realm.within(self.id);
        let dropped = self.sg.drop_realm(index);
        if dropped {
            self.sync_net.borrow_mut().remove(&index);
        }
        dropped
    }

    /// Get the runtime configuration.
    pub fn config(&self) -> &JsRuntimeConfig {
        &self.config
    }

    /// Set the microtask job iteration limit per `run_jobs` turn.
    pub fn set_max_job_iterations(&mut self, limit: u64) {
        self.config.max_job_iterations = limit;
        self.apply_job_cap(self.deadline.armed.get());
    }

    /// Set the timeout for job execution.
    pub fn set_job_timeout(&mut self, timeout: Option<Duration>) {
        self.config.timeout = timeout;
        self.sg.jobs.timeout = timeout;
    }

    /// Run all currently pending jobs (microtasks and async completions).
    pub fn run_jobs(&mut self) -> Result<(), JsError> {
        self.sg.run_jobs()
    }

    /// Set the console output handler. From now on each console call also
    /// notes where it was called from (one walk of the call stack per call).
    pub fn set_console_handler(&mut self, handler: ConsoleHandler) {
        let handler = Arc::new(handler);
        self.console_handler = Some(handler.clone());
        self.sg.set_console_handler(handler);
        self.rebuild_console_live();
    }

    /// Also hand each console call to `handler` as its shape line: each
    /// argument's type, and a string's length (see `describe::redacted_text`),
    /// whatever [`set_console_redaction`](Self::set_console_redaction) says.
    /// For an embedder whose console handler keeps the page's text for one
    /// reader and must give another reader none of it. Called after the
    /// console handler, for the same call, and only while one is set.
    pub fn set_console_shape_handler(&mut self, handler: ConsoleHandler) {
        let handler = Arc::new(handler);
        self.console_shape_handler = Some(handler.clone());
        self.sg.set_console_shape_handler(handler);
        self.rebuild_console_live();
    }

    /// Hand each console call to the handlers as it is made, while `live`
    /// says so (asked once per call), instead of at the next flush: an
    /// embedder whose reader must see the console of a script that is
    /// still running (T6d). Calls held from before go first, so each call
    /// is handed over once and in order. Past 200 hand-overs in one second
    /// the calls are held as before (a hand-over also carries what was
    /// held, so this caps hand-overs, not calls), and a line saying how
    /// many were dropped comes ahead of the next ones handed over. Calls
    /// go to the handlers set at the time of the call, whichever order
    /// they were set in. `None`: flushes only.
    pub fn set_console_live(&mut self, live: Option<ConsoleLive>) {
        let live = live.map(Arc::new);
        self.console_live = live.clone();
        self.sg.set_console_live(live);
        self.rebuild_console_live();
    }

    fn rebuild_console_live(&mut self) {
        let _ = &self.console_live;
    }

    /// Keep the number of console calls held for the next flush in
    /// `counter`, which any thread may read: past the live rate cap a
    /// running script's calls wait for its end, and a script that hangs
    /// after a hot loop never gets there (T6d review). `None`: not kept.
    pub fn set_console_held_counter(&mut self, counter: Option<Arc<std::sync::atomic::AtomicUsize>>) {
        self.sg.set_console_held_counter(counter);
    }

    /// Hand the handler each console argument's type, and a string's length,
    /// instead of its text (see `describe::redacted_text`): for an embedder
    /// that records console calls where page text must not go. Off by
    /// default. The flag lives here, in Rust: no page script can change it.
    pub fn set_console_redaction(&mut self, on: bool) {
        self.sg.set_console_redaction(on);
    }

    /// Describe page errors for [`take_error_reports`](Self::take_error_reports):
    /// uncaught exceptions, those the embedder's scripts report, and
    /// promises rejected with no handler. Off by default. `keep_text` keeps
    /// each message's text, which carries whatever the page put in it
    /// (cookies, form values, tokens): never for a log that will be shared.
    pub fn set_error_reports(&mut self, on: bool, keep_text: bool) {
        self.sg.set_error_reports(on, keep_text);
    }

    /// Announce promise rejections to the embedder's scripts, for the
    /// page's `unhandledrejection` and `rejectionhandled` events. Off by
    /// default. On: when a turn of page script ends (a script, a kept call,
    /// a host turn, [`run_jobs`](Self::run_jobs)) and its microtasks have
    /// run, each promise rejected with no handler is handed to the host
    /// object's `fireRejection` of the realm whose code rejected it, as
    /// `("unhandledrejection", promise, reason)`, oldest first, with a
    /// microtask drain after each; `false` back means a listener canceled
    /// the event, and that rejection is then left out of the error reports.
    /// A promise announced this way that gets a handler later is handed
    /// over once more, as `("rejectionhandled", promise, reason)`, at the
    /// end of the turn the handler was added in. A realm with no
    /// `fireRejection` has no events: its rejections are reported as before.
    /// When a turn's end leaves rejections unannounced, the host object's
    /// `wakeSoon` is called (no arguments) to ask for another turn.
    pub fn set_rejection_events(&mut self, on: bool) {
        self.sg.set_rejection_events(on);
    }

    /// Announce uncaught exceptions to the embedder's scripts, for the
    /// page's `error` event (HTML "report an exception"). Off by default.
    /// On: an exception a page script ends with
    /// ([`evaluate_script_named`](Self::evaluate_script_named), a module),
    /// or one the embedder's scripts hand to the host object's
    /// `reportError` (a listener's, a timer's), is first handed to the host
    /// object's `fireError` of the realm it happened in, as
    /// `(value, text, path, line, column)`. `false` back means a listener
    /// canceled the event, and that exception is then left out of the error
    /// reports. An exception thrown during the hand-over is reported and
    /// not handed over; nothing is handed over after the watchdog stopped
    /// the turn. A realm with no `fireError` has no event.
    pub fn set_error_events(&mut self, on: bool) {
        self.sg.set_error_events(on);
    }

    /// Say what the page script evaluated as `name`
    /// ([`evaluate_script_named`](Self::evaluate_script_named), a module's
    /// URL) is, for the realm entered: the script at `url`, and whether its
    /// errors are reported to the page without detail (`muted`, HTML's
    /// "muted errors": a script of another origin). An announced exception
    /// ([`set_error_events`](Self::set_error_events)) names `url` as its
    /// file; one thrown by a `muted` script, or by a script never
    /// registered, is announced as "Script error." with no file, position
    /// or value. The script's code carries that from when it is compiled,
    /// and code it makes at run time carries it too: what an event says is
    /// decided by the code that was running where the error was thrown.
    /// At most 4096 scripts are kept; past that a script is an
    /// unregistered one.
    pub fn register_script(&mut self, name: &str, url: &str, muted: bool) {
        self.sg.register_script(name, url, muted);
    }

    /// The URL of the document in the realm entered: the file an announced
    /// exception names when it was thrown by code with no script of its
    /// own (`eval` code, a handler attribute).
    pub fn set_document_url(&mut self, url: &str) {
        self.sg.set_document_url(url);
    }

    /// Keep the source of each named script and module so a later error can
    /// quote the text around its position. Off by default, and turning it
    /// off drops whatever was kept. The page cannot see this.
    pub fn set_capture_script_sources(&mut self, on: bool) {
        self.sources.set_enabled(on);
    }

    /// The source last evaluated as `path`, when capture is on.
    pub fn script_source(&self, path: &str) -> Option<String> {
        self.sources.get(path)
    }

    /// The page errors since the last call (with reports on), oldest first:
    /// exceptions, then modules that threw after a top-level `await`, then
    /// promises still rejected with no handler. Runs none of the page's
    /// code.
    pub fn take_error_reports(&mut self) -> Vec<ErrorReport> {
        self.sg.take_error_reports()
    }

    /// What listeners and timers threw since the last call (reported by
    /// the embedder's scripts through the host natives), as text:
    /// `TypeError: x is not a function`, a thrown object as
    /// `[object Object]` (see `describe::text`). Held for at most 1024.
    pub fn take_reported_errors(&mut self) -> Vec<String> {
        self.sg.take_reported_errors()
    }

    /// Unimplemented members the embedder's scripts reported page script
    /// reaching (`__rk.unsupported(interface, member)`) since the last call:
    /// `(interface, member, times, first caller's position)`. At most 64
    /// members are held.
    pub fn take_unsupported(&mut self) -> Vec<(String, String, u64, Option<ScriptPosition>)> {
        self.sg.take_unsupported()
    }

    /// Evaluate one of the embedder's own scripts (never page script) as
    /// the body of a function whose parameter `__rk` is the host object:
    /// `__rk.reportError(e)` reports what a listener or timer threw,
    /// `__rk.unsupported(interface, member)` an unimplemented member. The
    /// object is reachable only from the closures such a script builds, so
    /// page script cannot report, forge or read through it.
    /// BINDINGS-PARSE-ONCE: embedder sources this runtime has parsed from source text so far
    /// (`evaluate_with_host`, `evaluate_script`): what a realm build costs in parsing.
    pub fn embedder_parses(&self) -> u64 {
        {
            self.sg.embedder_parses()
        }
    }

    /// Every parse this runtime's context has begun, through any entry point (`parse-count` patch):
    /// the sound count that `embedder_parses` is the install-path part of. A difference of two reads
    /// is what ran between them.
    pub fn total_parses(&self) -> u64 {
        {
            self.sg.total_parses()
        }
    }

    /// BINDINGS-PARSE-ONCE: distinct sources this runtime's context keeps parsed for its life.
    pub fn kept_parses(&self) -> usize {
        {
            self.sg.kept_parses()
        }
    }

    pub fn evaluate_with_host(&mut self, source: &str) -> Result<JsValue, JsError> {
        self.call_with_host(source, &[], false, false)
    }

    /// [`evaluate_with_host`](Self::evaluate_with_host) for one of the bindings' own install
    /// scripts, the same text in every realm (BINDINGS-PARSE-ONCE): parsed once per runtime and
    /// kept for its life, each realm analysing and compiling its own copy. Only a `'static` text,
    /// so a source built per call (a host turn's arguments) cannot be kept by mistake. The text must
    /// also be the same in every realm: a leaked or `OnceLock`-built string that differs per realm
    /// would be kept once per variant, for the runtime's life.
    pub fn install_with_host(&mut self, source: &'static str) -> Result<JsValue, JsError> {
        self.call_with_host(source, &[], false, true)
    }

    /// [`evaluate_with_host`](Self::evaluate_with_host) with `args`, read as
    /// `__a[0]`, `__a[1]`, ...: values that change from call to call, kept
    /// out of the body so it is compiled once (IDLE-GROWTH).
    pub fn evaluate_with_host_args(&mut self, source: &str, args: &[&str]) -> Result<JsValue, JsError> {
        self.call_with_host(source, args, false, false)
    }

    /// Give the host object of the realm entered these names as own
    /// properties (`undefined` until an embedder's script fills one in),
    /// before any script runs in it: what the embedder probes
    /// (`__rk.net ? ... : ...`) is then always an own property. A name the
    /// host already has is left alone.
    pub fn reserve_host_slots(&mut self, names: &[&str]) -> Result<(), JsError> {
        #[cfg(feature = "tape")]
        tape::note(|| tape::Entry::Slots { shared: false, names: tape::names(names) });
        self.realm_gone()?;
        self.sg.reserve_slots(false, names)
    }

    /// Give the entered realm's host object a symbol under each name that no page can come by:
    /// properties it keys are in no list of keys and reach no proxy trap.
    pub fn define_private_symbols(&mut self, names: &[&str]) -> Result<(), JsError> {
        #[cfg(feature = "tape")]
        tape::note(|| tape::Entry::Symbols(tape::names(names)));
        self.realm_gone()?;
        self.sg.define_private_symbols(names)
    }

    /// [`reserve_host_slots`](Self::reserve_host_slots) for the object
    /// every realm's host object holds as `shared`: each name is an own
    /// property of it from now on. A name it already has (a later realm
    /// reserving again) is left alone.
    pub fn reserve_shared_slots(&mut self, names: &[&str]) -> Result<(), JsError> {
        #[cfg(feature = "tape")]
        tape::note(|| tape::Entry::Slots { shared: true, names: tape::names(names) });
        self.sg.reserve_slots(true, names)
    }

    /// Run a function body that holds the host object (`__rk`, as
    /// [`evaluate_with_host`](Self::evaluate_with_host)) as a turn of page
    /// script: for the engine's own dispatches (a key, typed text), in
    /// which the page's listeners run. What `evaluate` does around page
    /// script is done here too: the deadline stop is consumed, a job-queue
    /// limit or timeout fails the turn, and an error is reported.
    ///
    /// `args` are strings the body reads as `__a[0]`, `__a[1]`, ...: text
    /// that must not be written into the source (what the user typed),
    /// which is compiled, may be quoted in an error and may be captured
    /// for a log.
    pub fn evaluate_host_turn(&mut self, source: &str, args: &[&str]) -> Result<JsValue, JsError> {
        self.call_with_host(source, args, true, false)
    }

    /// How many of the embedder's own scripts (host turns, host bookkeeping)
    /// this runtime has compiled: each is compiled once per realm while it
    /// stays in the cache. For tests.
    #[doc(hidden)]
    pub fn host_script_compiles(&self) -> u64 {
        self.sg.host_script_compiles()
    }

    /// `install`: one of the bindings' own install scripts (`install_with_host`), parsed once per
    /// runtime; any other source goes through the per-realm function cache.
    fn call_with_host(&mut self, source: &str, args: &[&str], turn: bool, install: bool) -> Result<JsValue, JsError> {
        self.realm_gone()?;
        if let Some(tap) = self.source_tap.as_ref() {
            tap(source);
        }
        #[cfg(feature = "tape")]
        tape::note(|| tape::Entry::Script { text: source.to_owned(), host: true, args: tape::names(args), kept: false });
        let result = self.sg.call_with_host(source, args, true, install);
        if turn {
            self.consume_interrupt();
        }
        result
    }

    /// Set up console API: `console.log`, `info`, `warn`, `error` and
    /// `debug` are native functions, and so is every other member of the
    /// Console namespace ([`diag::Diagnostics::console_member`]). Without a handler a call does nothing;
    /// with one its line is built at the call (no page code runs) and queued
    /// in Rust with the caller's position. Nothing on `console` or anywhere
    /// else page script can reach turns redaction off or adds to the queue.
    fn setup_console(&mut self) -> Result<(), JsError> {
        Ok(())
    }

    /// Install `WebAssembly` in the current realm (WASM W1,
    /// docs/design/WASM-W1.md). The bindings call it per realm when the
    /// engine's flag is on.
    pub fn enable_webassembly(&mut self) -> Result<(), JsError> {
        self.sg.enable_webassembly()
    }

    /// Evaluate JavaScript code as one of the embedder's own scripts: its
    /// frames are passed over in error reports and console positions (the
    /// page's own scripts go through
    /// [`evaluate_script_named`](Self::evaluate_script_named)).
    pub fn evaluate_script(&mut self, source: &str) -> Result<JsValue, JsError> {
        self.evaluate(source, None, false, false)
    }

    /// [`evaluate_script`](Self::evaluate_script) for one of the bindings' own install scripts
    /// (BINDINGS-PARSE-ONCE), as [`install_with_host`](Self::install_with_host): a fixed text, the same
    /// in every realm.
    pub fn install_script(&mut self, source: &'static str) -> Result<JsValue, JsError> {
        self.evaluate(source, None, false, true)
    }

    /// Evaluate JavaScript code as a script of the page's own with no name
    /// (a test's script that stands for a page's): unnamed, as
    /// [`evaluate_script`](Self::evaluate_script), so its frames are passed
    /// over in reports and its uncaught exception is not announced; but it
    /// is the document's code, not the embedder's: what it rejects is
    /// announced to the page, and an error raised for its calls is its own.
    pub fn evaluate_document_script(&mut self, source: &str) -> Result<JsValue, JsError> {
        self.evaluate(source, None, true, false)
    }

    /// Evaluate JavaScript code as the script `path`: error positions,
    /// stacks and console call sites name it. A `path` that does not parse
    /// as a URL (`inline#3`) leaves dynamic `import()` resolving against the
    /// document, as an unnamed script does.
    pub fn evaluate_script_named(&mut self, source: &str, path: &str) -> Result<JsValue, JsError> {
        self.evaluate(source, Some(path), false, false)
    }

    /// Hand every source this runtime evaluates from now on to `tap`, the
    /// embedder's own scripts included (`None` stops). For tests that pin
    /// what may never be written into script source, such as text the user
    /// typed; nothing else should hold on to what it is shown.
    #[doc(hidden)]
    pub fn tap_sources(&mut self, tap: Option<std::rc::Rc<dyn Fn(&str)>>) {
        self.source_tap = tap;
    }

    /// Keep from running any page script (named, an inline one or a string timer) whose text
    /// contains one of `texts`: the shield's curated script filters for this document's site
    /// (uBlock Origin's `##^script:has-text`). It is not run at all, as if the page never had
    /// it; the embedder's own scripts are not filtered.
    pub fn set_script_filter(&mut self, texts: Vec<String>) {
        *self.script_filter.borrow_mut() = texts;
    }

    fn evaluate(&mut self, source: &str, path: Option<&str>, documents: bool, install: bool) -> Result<JsValue, JsError> {
        self.realm_gone()?;
        if (documents || path.is_some()) && filtered(&self.script_filter, source) {
            info!(script = path.unwrap_or("unnamed"), "Page script not run: a shield script filter matches it");
            return Ok(JsValue::Undefined);
        }
        trace!(len = source.len(), "Evaluating script");
        if let Some(tap) = self.source_tap.as_ref() {
            tap(source);
        }
        #[cfg(feature = "tape")]
        tape::note(|| tape::Entry::Script { text: source.to_owned(), host: false, args: Vec::new(), kept: false });

        {
            if let Some(path) = path {
                self.sources.remember(path, source);
            }
            let result = self.sg.evaluate_script(source, path, documents, true, install);
            self.consume_interrupt();
            self.flush_console_logs();
            result
        }
    }

    /// Evaluate `source`, which must give a function, and keep that function: the embedder calls it later
    /// by handle ([`Self::call_kept`]) instead of looking it up by name, so script that replaces or deletes
    /// the global it came from does not change what the embedder calls.
    pub fn keep_function(&mut self, source: &str) -> Result<KeptFunction, JsError> {
        {
            #[cfg(feature = "tape")]
            tape::note(|| tape::Entry::Script { text: source.to_owned(), host: false, args: Vec::new(), kept: true });
            self.sg.keep_function(source)
        }
    }

    /// Call a function kept with [`Self::keep_function`], with string, number, boolean or null arguments
    /// (anything else is passed as undefined). It runs as a script does: the microtask drain and the
    /// interrupt state after it, and an exception is an `Err`.
    pub fn call_kept(&mut self, function: KeptFunction, args: &[JsValue]) -> Result<JsValue, JsError> {
        self.sg.call_kept(function, args)
    }

    /// Bound loop iterations within a script frame. A limit stop bypasses
    /// JavaScript catch handlers. SG counts completed loop back-edges.
    pub fn set_loop_iteration_limit(&mut self, max_iterations: u64) {
        self.set_loop_iteration_limits(max_iterations, max_iterations);
    }

    /// [`set_loop_iteration_limit`](Self::set_loop_iteration_limit), with its own limit while a watchdog turn is open:
    /// the turn's time ends a runaway there, so a long loop that would end may be let go on. `u64::MAX` is none.
    pub fn set_loop_iteration_limits(&mut self, max_iterations: u64, in_a_turn: u64) {
        self.loop_limit = (max_iterations, in_a_turn);
        self.apply_loop_limit(self.deadline.armed.get());
    }

    fn apply_loop_limit(&mut self, armed: bool) {
        self.sg.set_loop_iteration_limit(if armed { self.loop_limit.1 } else { self.loop_limit.0 });
    }

    /// Stop script that is still running at `at`: from then on every host
    /// function fails, before it does anything, with an error the script
    /// cannot catch, so the whole call stack unwinds to whoever started
    /// it. `None` lifts it.
    pub fn set_execution_deadline(&mut self, at: Option<std::time::Instant>) {
        self.deadline.at.set(at);
        self.deadline.hit.set(false);
        self.deadline.late.set(None);
    }

    /// Whether the deadline has stopped a host call since it was last set
    /// or asked about, or the view's interrupt word stops the running turn
    /// (which stays true until the turn ends).
    pub fn take_deadline_hit(&mut self) -> bool {
        let (hit, interrupted) = (self.deadline.hit.replace(false), self.deadline.interrupted());
        if (hit || interrupted) && !self.deadline.stopped_by_hand() {
            self.deadline.note_stop();
        }
        hit || interrupted
    }

    /// How many turns ended at their time limit, as far as [`Self::take_deadline_hit`] was asked. One that was
    /// stopped by hand, or with its page, does not count.
    pub fn stops(&self) -> u32 {
        self.deadline.stops.get()
    }

    /// Give this runtime its view's control block: from now on another
    /// thread can stop the running turn by its interrupt word, at the next
    /// call (host calls included) or loop back-edge. `None` takes it away.
    pub fn set_view_control(&mut self, control: Option<Arc<control::ViewControl>>) {
        match &control {
            Some(c) => self.sg.set_interrupt(c.word().clone(), if self.deadline.armed.get() { self.deadline.turn.get() } else { 0 }),
            None => self.sg.clear_interrupt(),
        }
        *self.deadline.control.borrow_mut() = control;
    }

    /// Open a turn on `stamp` for this runtime's view, with `budget` before
    /// the watchdog stops it, and return its id. Without a view control
    /// nothing is published and the id is 0. Every `begin_turn` is paired
    /// with an [`JsRuntime::end_turn`] on the same stamp.
    pub fn begin_turn(&mut self, stamp: &Arc<control::ThreadStamp>, budget: Duration) -> u64 {
        let Some(control) = self.deadline.control.borrow().clone() else {
            return 0;
        };
        let turn = stamp.begin_turn(&control, budget);
        *self.deadline.stamp.borrow_mut() = Some(stamp.clone());
        self.deadline.graced.set(false);
        self.set_turn(turn);
        turn
    }

    /// Close what [`JsRuntime::begin_turn`] opened.
    pub fn end_turn(&mut self, stamp: &control::ThreadStamp) {
        // HIWAVE PATCH (regex-input-copy): the engine keeps a copy of the last long Latin-1 regexp
        // input, with the string, between matches; it must not pin the page's string past the turn.
        self.sg.end_turn();
        if self.deadline.control.borrow().is_none() {
            return;
        }
        stamp.end_turn();
        let open = stamp.current_turn();
        if open == 0 {
            *self.deadline.stamp.borrow_mut() = None;
        }
        self.set_turn(open);
    }

    /// The turn the interrupt word is compared with.
    fn set_turn(&mut self, turn: u64) {
        self.deadline.turn.set(turn);
        self.arm(turn != 0);
    }

    /// The job cap a microtask drain may run to while a watchdog turn is open (H19c): the
    /// interrupt bounds the time, so the cap can be higher than
    /// the config's. Outside an open turn (no watchdog, e.g. a chrome IPC evaluation) the
    /// config's cap holds. 0 turns the raise off.
    pub fn set_armed_max_job_iterations(&mut self, limit: u64) {
        self.armed_job_cap = limit;
        let armed = self.deadline.armed.get();
        self.apply_job_cap(armed);
    }

    fn apply_job_cap(&mut self, armed: bool) {
        let cap = if armed {
            self.config.max_job_iterations.max(self.armed_job_cap)
        } else {
            self.config.max_job_iterations
        };
        self.sg.jobs.limit = cap;
    }

    /// Whether the runtime stops the running turn by the word (`ALL` it always does).
    fn arm(&mut self, armed: bool) {
        self.deadline.armed.set(armed);
        self.apply_job_cap(armed);
        self.apply_loop_limit(armed);
        if let Some(c) = self.deadline.control.borrow().as_ref() {
            self.sg.set_interrupt(c.word().clone(), if armed { self.deadline.turn.get() } else { 0 });
        }
    }

    /// Moves a stopped turn once to a short `STOP_GRACE` turn so queued reactions / finalizers run cleanly.
    fn consume_interrupt(&mut self) {
        if !self.deadline.armed.get() || self.deadline.graced.get() {
            return;
        }
        if !(self.deadline.interrupted() || self.deadline.hit.get()) {
            return;
        }
        if self.deadline.control.borrow().as_ref().is_some_and(|c| c.stops(control::ALL)) {
            return;
        }
        self.deadline.hit.set(true);
        self.deadline.graced.set(true);
        self.deadline
            .at
            .set(Some(std::time::Instant::now() + control::STOP_GRACE));
        let control = self.deadline.control.borrow().clone();
        let stamp = self.deadline.stamp.borrow().clone();
        if let (Some(control), Some(stamp)) = (control, stamp) {
            stamp.end_turn();
            let grace = stamp.begin_turn(&control, control::STOP_GRACE);
            self.set_turn(grace);
            let _ = self.sg.run_jobs();
        }
    }

    /// [`evaluate_bookkeeping`](Self::evaluate_bookkeeping) for what the
    /// embedder's scripts keep on the host object: `body` is a function
    /// body whose `__rk` is the host object (`return __rk.now();`). The
    /// same rules: the interrupt word does not stop it, no promise jobs
    /// run, and it must call none of the page's functions.
    pub fn evaluate_host_bookkeeping(&mut self, body: &str) -> Result<JsValue, JsError> {
        self.evaluate_host_bookkeeping_with(body, &[])
    }

    /// [`evaluate_host_bookkeeping`](Self::evaluate_host_bookkeeping) with
    /// `args`, which the body reads as `__a[0]`, `__a[1]`, ...: values that
    /// change from call to call go here, not into the body, so the body is
    /// compiled once (IDLE-GROWTH).
    pub fn evaluate_host_bookkeeping_with(&mut self, body: &str, args: &[&str]) -> Result<JsValue, JsError> {
        self.realm_gone()?;
        let was_armed = self.deadline.armed.get();
        if was_armed {
            self.arm(false);
        }
        let result = self.sg.call_with_host(body, args, false, false);
        if was_armed {
            self.arm(true);
        }
        result
    }

    /// Evaluate the embedder's own bookkeeping script (reading a queue or a
    /// table the page's script filled), which the interrupt word never
    /// stops: a stop landing in it would lose what it reads, such as the
    /// requests a stopped turn's callbacks made. Only for short script that
    /// calls none of the page's functions. Runs no promise jobs (they are
    /// the page's, and run at the next evaluation); [`ALL`](control::ALL)
    /// still stops it.
    pub fn evaluate_bookkeeping(&mut self, source: &str) -> Result<JsValue, JsError> {
        self.realm_gone()?;
        let was_armed = self.deadline.armed.get();
        if was_armed {
            self.arm(false);
        }
        let result = self.sg.evaluate_script(source, None, false, false, false);
        if was_armed {
            self.arm(true);
        }
        result
    }

    /// How long after the deadline the host call that stopped script came,
    /// once per stop. Script is only stopped where it calls the host, so
    /// this is the time it ran on past its budget.
    pub fn take_deadline_overrun(&mut self) -> Option<std::time::Duration> {
        self.deadline.late.take()
    }

    /// Hand the console calls made since the last flush to the handler
    /// now (module evaluation and job runs do not end in an
    /// `evaluate_script`, which flushes).
    pub fn flush_console(&mut self) {
        self.flush_console_logs();
    }

    /// Flush console logs and call handler.
    fn flush_console_logs(&mut self) {
        let Some(handler) = self.console_handler.clone() else {
            return;
        };

        { let _ = handler; self.sg.flush_console(); }
    }

    /// Set only the host re-entry cap. The frame cap and the operand-stack
    /// cap are left as they are.
    pub fn set_host_reentry_limit(&mut self, limit: usize) {
        self.sg.set_host_reentry_limit(limit);
    }

    pub fn install_reentry_probe(&mut self) {
        self.sg.install_reentry_probe();
    }

    /// DIALOGS: set the handler `__rk.modal(json)` calls for an alert, confirm or prompt, in every
    /// realm of this runtime: it takes the calling document's origin as the embedder gave it
    /// ([`Self::set_realm_origin`]; `null` if never given) and web_dialogs.js's request JSON, and
    /// returns the answer's JSON, blocking, with the wait outside the script budget (as
    /// `netSync`'s). `None` removes it (`modal` then returns `null`).
    pub fn set_modal_handler(&mut self, handler: Option<std::rc::Rc<dyn Fn(&str, &str) -> String>>) {
        { *self.modal.borrow_mut() = handler; }
    }

    /// SYNC-XHR: set the handler `__rk.netSync(json)` calls for a synchronous request in the entered
    /// realm: it takes the bridge's request JSON and returns the answer's JSON, blocking. `None`
    /// removes it. A realm with none has the main realm's; without that `netSync` returns `null`.
    pub fn set_sync_net_handler(&mut self, handler: Option<std::rc::Rc<dyn Fn(&str) -> String>>) {
        let index = self.current_realm.within(self.id);
        let mut handlers = self.sync_net.borrow_mut();
        match handler {
            Some(handler) if index != RealmId::NONE => handlers.insert(index, handler),
            _ => handlers.remove(&index),
        };
    }

    /// Leave `bytes` for the embedder's scripts to take once with
    /// `__rk.takeBytes(key)`, as an `ArrayBuffer`. Whoever stashes also
    /// tells script the key; bytes nobody takes are dropped with
    /// [`drop_stashed_bytes`](Self::drop_stashed_bytes).
    pub fn stash_bytes(&mut self, key: u64, bytes: Vec<u8>) {
        self.sg.byte_stash.borrow_mut().insert(key, bytes);
    }

    /// [`stash_bytes`](Self::stash_bytes) for bytes held as standard
    /// base64. `false` (and nothing stashed) when `base64` is not base64.
    pub fn stash_base64(&mut self, key: u64, base64: &str) -> bool {
        self.sg.stash_base64(key, base64)
    }

    /// The bytes behind a blob URL (its fragment, if any, is not part of
    /// the name), for the document in `realm`: `None` when nothing stands
    /// behind it or it belongs to another origin. Reads the host's store:
    /// no script runs.
    pub fn blob_bytes(&self, realm: RealmId, url: &str) -> Option<Vec<u8>> {
        return self.sg.blobs.borrow().get(realm.within(self.id), url.split('#').next().unwrap_or(url)).map(|r| r.bytes.clone());
    }

    /// The blob URLs the document in `realm` may read, as a handle of their own.
    pub fn blob_urls(&self, realm: RealmId) -> BlobUrls {
        BlobUrls {
            blobs: self.sg.blobs.clone(),
            realm: realm.within(self.id),
        }
    }

    /// The origin of the document in `realm` (`null` for an opaque one),
    /// as the embedder knows it. Blob URLs made there carry it, and only
    /// documents of it reach them. A realm never told is opaque.
    pub fn set_realm_origin(&mut self, realm: RealmId, origin: &str) {
        let realm = realm.within(self.id);
        if realm != RealmId::NONE {
            self.sg.blobs.borrow_mut().set_origin(realm, origin.to_owned());
        }
    }

    /// Where the random part of a blob URL comes from: `n` bytes of the
    /// OS random source. Without one, nothing is kept behind a blob URL.
    pub fn set_blob_random(&mut self, random: fn(usize) -> Option<Vec<u8>>) {
        self.sg.blobs.borrow_mut().random = Some(random);
    }

    /// Bound what this runtime's blob URLs keep alive, in bytes (the
    /// default is 256 MiB).
    pub fn set_blob_store_limit(&mut self, bytes: usize) {
        self.sg.blobs.borrow_mut().limit = Some(bytes);
    }

    /// The slot canvas pixels cross in (`__rk.pixelsOut`, `__rk.pixelsIn`):
    /// the embedder's canvas code holds a clone.
    pub fn pixel_slot(&self) -> PixelSlot {
        self.sg.pixel_slot.clone()
    }

    /// Force a full garbage collection on this runtime's heap.
    pub fn collect_gc(&mut self) {
        self.sg.collect();
    }

    /// Forget the bytes stashed under `key`, if script did not take them.
    pub fn drop_stashed_bytes(&mut self, key: u64) {
        self.sg.byte_stash.borrow_mut().remove(&key);
    }

    /// Shared handle to the runtime's raw byte stash (`__rk.stashBytes` / `__rk.takeBytes`),
    /// allowing host bindings such as MSE `appendBuffer` to consume binary `ArrayBuffer`
    /// payloads directly without UTF-16/UTF-8 string conversion.
    pub fn byte_stash(&self) -> std::rc::Rc<std::cell::RefCell<std::collections::HashMap<u64, Vec<u8>>>> {
        self.sg.byte_stash.clone()
    }

    /// Define a global function `name` that calls `function`.
    pub fn register_host_function(
        &mut self,
        name: &str,
        length: usize,
        function: HostFunction,
    ) -> Result<(), JsError> {
        self.register_native(name, length, Box::new(move |args, _| function(args)), false, None)
    }

    /// [`register_host_function`](Self::register_host_function) for a
    /// dispatcher whose argument `op_arg` names the operation: the host
    /// call timing (`host_calls`, SCRIPT-SPLIT) keeps a row per operation.
    pub fn register_host_function_by_op(
        &mut self,
        name: &str,
        length: usize,
        op_arg: usize,
        function: HostFunction,
    ) -> Result<(), JsError> {
        self.register_native(name, length, Box::new(move |args, _| function(args)), false, Some(op_arg))
    }

    /// Register `name` in the current realm: a function that answers with a new object carrying the
    /// `[[IsHTMLDDA]]` slot (Annex B.3.6): `typeof` "undefined", falsy, `== null`. This is what `document.all`
    /// is; the page-facing prototype and members are set by script. Each call makes a distinct object.
    pub fn register_html_dda_function(&mut self, name: &str) -> Result<(), JsError> {
        #[cfg(feature = "tape")]
        tape::note(|| tape::Entry::Function { name: name.to_owned(), length: 0, kind: "dda" });
        self.sg.register_html_dda(name)
    }

    /// Register `name` in the current realm: a function that answers with a
    /// native handle (see [`handle`]): an object owning the Rust value
    /// `function` returns, released after the object is collected; `null` when
    /// `function` returns `None` (DOM-NODE-TABLE). An object as the call's last
    /// argument is the handle's prototype (otherwise it has none), so a handle
    /// can be the script-facing object itself rather than a second object.
    pub fn register_handle_function(
        &mut self,
        name: &str,
        length: usize,
        function: HandleFunction,
    ) -> Result<(), JsError> {
        #[cfg(feature = "tape")]
        tape::note(|| tape::Entry::Function { name: name.to_owned(), length, kind: "handle" });
        #[cfg(feature = "tape")]
        let function = tape::handle_answers(name, function);
        self.sg.register_handle(name, length, function)
    }

    /// Register `name` in the current realm: the DOM-NODE-TABLE sweep's move, done natively. Called as
    /// `name(...args, table, tokens, slot, existing)`: `function(args)` names the groups; for
    /// each, every member `table[k]` (an object, when there is one) moves to the group's token:
    /// `table[k]` is deleted, `member[slot].tok` (an existing data property of the caller's
    /// record) is set to the token, and the token's `ws` gets
    /// it. A key with a token in `tokens` takes `existing(key)` (the live token or null) and
    /// adds to it; otherwise a new token `{ root, ws, n, byId: null, r }` is made, whose `r` is
    /// a handle owning the group's payload. Answers `[key, token, ...]` for the new tokens.
    /// Everything it writes is an own data property of the caller's own null-prototype objects,
    /// so no script-visible accessor runs.
    pub fn register_group_function(
        &mut self,
        name: &str,
        length: usize,
        function: GroupFunction,
    ) -> Result<(), JsError> {
        #[cfg(feature = "tape")]
        tape::note(|| tape::Entry::Function { name: name.to_owned(), length, kind: "group" });
        self.sg.register_group(name, length, function)
    }

    /// [`register_host_function`](Self::register_host_function), also
    /// handing `function` the position of the page's innermost frame that
    /// led to the call (the embedder's own frames and those in no named
    /// script passed over; one walk of the VM's frames per call).
    pub fn register_host_function_with_caller(
        &mut self,
        name: &str,
        length: usize,
        function: HostFunctionWithCaller,
    ) -> Result<(), JsError> {
        self.register_native(name, length, function, true, None)
    }

    /// [`register_host_function`](Self::register_host_function), also handing
    /// `function` the page's frames that led to the call, innermost first, with their
    /// function names: the embedder's own frames and those in no named script passed
    /// over (`diag::page_stack_for_log`). One walk of the VM's frames per call; runs no script.
    /// For rare calls whose origin is worth a log line (a navigation, NAV-FORMS).
    pub fn register_host_function_with_stack(
        &mut self,
        name: &str,
        length: usize,
        function: HostFunctionWithStack,
    ) -> Result<(), JsError> {
        #[cfg(feature = "tape")]
        tape::note(|| tape::Entry::Function { name: name.to_owned(), length, kind: "stack" });
        #[cfg(feature = "tape")]
        let function: HostFunctionWithStack = tape::answers(name, function);
        self.sg.register_stack(name, length, function)
    }

    fn register_native(
        &mut self,
        name: &str,
        length: usize,
        function: HostFunctionWithCaller,
        with_caller: bool,
        op_arg: Option<usize>,
    ) -> Result<(), JsError> {
        #[cfg(feature = "tape")]
        tape::note(|| tape::Entry::Function { name: name.to_owned(), length, kind: "plain" });
        #[cfg(feature = "tape")]
        let function: HostFunctionWithCaller = tape::answers(name, function);
        let slot = host_calls::slot(name);
        let wrapped: HostFunctionWithCaller = Box::new(move |args, caller| {
            let mut call = host_calls::enter(slot);
            if call.timed() {
                if let Some(i) = op_arg {
                    let op = args.get(i).and_then(|v| match v {
                        JsValue::String(s) => Some(s.as_str()),
                        _ => None,
                    });
                    call.op(host_calls::op_key(op));
                }
            }
            function(args, caller)
        });
        self.sg.register_plain(name, length, wrapped, with_caller)
    }

    /// Register `name` in the current realm: a function that runs its first
    /// argument, synchronously, as a classic script of THIS realm (the one
    /// current now), whatever realm calls it, and returns its completion
    /// value. An exception the script throws propagates to the caller.
    ///
    /// For `document.write` (JETSTREAM-IFRAME-SYNC): a frame's written
    /// scripts run inside the `write` call, in the frame's realm, as the
    /// parser reaches them. A classic script, not an indirect `eval`: its
    /// top-level `let`/`class` go to the realm's global lexical scope, shared
    /// with the realm's other scripts. No job runs inside it, so no microtask checkpoint happens between written
    /// scripts, as in Chrome. The running script's deadline applies: past it,
    /// the call is refused like any host call.
    pub fn register_script_runner(&mut self, name: &str) -> Result<(), JsError> {
        #[cfg(feature = "tape")]
        tape::note(|| tape::Entry::Function { name: name.to_owned(), length: 1, kind: "runner" });
        self.sg.register_script_runner(name)
    }

    /// Set a global variable.
    pub fn set_global(&mut self, name: &str, value: JsValue) -> Result<(), JsError> {
        #[cfg(feature = "tape")]
        tape::note(|| tape::Entry::Global(name.to_owned(), value.clone()));
        self.globals.insert(name.to_string(), value.clone());

        // Set in the JS context
        let js_code = match value {
            JsValue::Undefined => format!("var {} = undefined;", name),
            JsValue::Null => format!("var {} = null;", name),
            JsValue::Boolean(b) => format!("var {} = {};", name, b),
            JsValue::Number(n) => format!("var {} = {};", name, n),
            JsValue::String(s) => format!("var {} = {:?};", name, s),
            _ => return Ok(()), // Complex types handled differently
        };

        self.evaluate_script(&js_code)?;
        Ok(())
    }

    /// Get a global variable.
    pub fn get_global(&mut self, name: &str) -> Result<JsValue, JsError> {
        self.evaluate_script(name)
    }

    /// Schedule a timeout (setTimeout equivalent).
    pub fn set_timeout(&mut self, code: &str, delay_ms: u32) -> TimerId {
        let id = TimerId::new();
        let timer = PendingTimer {
            callback: code.to_string(),
            delay: Duration::from_millis(delay_ms as u64),
            repeat: false,
        };

        self.timers.lock().unwrap().insert(id, timer);
        trace!(?id, delay_ms, "Timeout scheduled");
        id
    }

    /// Schedule an interval (setInterval equivalent).
    pub fn set_interval(&mut self, code: &str, interval_ms: u32) -> TimerId {
        let id = TimerId::new();
        let timer = PendingTimer {
            callback: code.to_string(),
            delay: Duration::from_millis(interval_ms as u64),
            repeat: true,
        };

        self.timers.lock().unwrap().insert(id, timer);
        trace!(?id, interval_ms, "Interval scheduled");
        id
    }

    /// Cancel a timeout or interval.
    pub fn clear_timer(&mut self, id: TimerId) {
        self.timers.lock().unwrap().remove(&id);
        trace!(?id, "Timer cleared");
    }

    /// Get pending timers that are due.
    pub fn get_due_timers(&self) -> Vec<(TimerId, String, bool)> {
        let timers = self.timers.lock().unwrap();
        timers
            .iter()
            .map(|(id, t)| (*id, t.callback.clone(), t.repeat))
            .collect()
    }

    /// Execute a timer callback.
    pub fn execute_timer(&mut self, id: TimerId) -> Result<(), JsError> {
        let timer = {
            let timers = self.timers.lock().unwrap();
            timers.get(&id).map(|t| (t.callback.clone(), t.repeat))
        };

        if let Some((callback, repeat)) = timer {
            self.evaluate_script(&callback)?;

            if !repeat {
                self.timers.lock().unwrap().remove(&id);
            }
        }

        Ok(())
    }

    /// Check if a global variable exists.
    pub fn has_global(&mut self, name: &str) -> bool {
        let check = format!("typeof {} !== 'undefined'", name);
        matches!(self.evaluate_script(&check), Ok(JsValue::Boolean(true)))
    }
}

/// SYNC-XHR: the slot behind `__rk.netSync` (see [`JsRuntime::set_sync_net_handler`]).
/// By realm; a realm with none of its own has the main one's.
type SyncNet = std::rc::Rc<std::cell::RefCell<std::collections::HashMap<usize, std::rc::Rc<dyn Fn(&str) -> String>>>>;

/// Run `wait` (a wait for the embedder, not script): the open turn's watchdog stamp is paused
/// through it, and the execution's deadline and the engine's charge (`outside_script_us`) are
/// moved by it.
fn outside_script<T>(open: &ExecutionDeadline, wait: impl FnOnce() -> T) -> T {
    let stamp = open.stamp.borrow().clone();
    let paused = stamp.as_ref().map_or(0, |stamp| stamp.pause_turn());
    let began = std::time::Instant::now();
    let answer = wait();
    let waited = began.elapsed();
    if let Some(stamp) = stamp.as_ref() {
        stamp.resume_turn(paused, waited.as_micros() as u64);
    }
    if let Some(at) = open.at.get() {
        open.at.set(Some(at + waited));
    }
    OUTSIDE_SCRIPT_US.with(|total| total.set(total.get().saturating_add(waited.as_micros() as u64)));
    answer
}

/// Texts that keep a page script from running ([`JsRuntime::set_script_filter`]), shared with
/// `__rk.runDocumentScript`.
type ScriptFilter = std::rc::Rc<std::cell::RefCell<Vec<String>>>;

/// DIALOGS: the slot behind `__rk.modal` (see [`JsRuntime::set_modal_handler`]).
type Modal = std::rc::Rc<std::cell::RefCell<Option<std::rc::Rc<dyn Fn(&str, &str) -> String>>>>;

/// Whether a shield script filter keeps `source` from running ([`JsRuntime::set_script_filter`]).
fn filtered(filter: &ScriptFilter, source: &str) -> bool {
    filter.borrow().iter().any(|text| source.contains(text.as_str()))
}

impl Default for JsRuntime {
    fn default() -> Self {
        Self::new().expect("Failed to create default JsRuntime")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_basic_evaluation() {
        let mut runtime = JsRuntime::new().unwrap();

        let result = runtime.evaluate_script("1 + 2").unwrap();
        assert!(matches!(result, JsValue::Number(n) if (n - 3.0).abs() < f64::EPSILON));
    }

    #[test]
    fn test_string_evaluation() {
        let mut runtime = JsRuntime::new().unwrap();

        let result = runtime.evaluate_script("'hello' + ' world'").unwrap();
        assert!(matches!(result, JsValue::String(s) if s == "hello world"));
    }

    #[test]
    fn test_boolean_evaluation() {
        let mut runtime = JsRuntime::new().unwrap();

        let result = runtime.evaluate_script("true && false").unwrap();
        assert!(matches!(result, JsValue::Boolean(false)));
    }

    #[test]
    fn test_global_variable() {
        let mut runtime = JsRuntime::new().unwrap();

        runtime
            .set_global("testVar", JsValue::Number(42.0))
            .unwrap();
        let result = runtime.evaluate_script("testVar * 2").unwrap();
        assert!(matches!(result, JsValue::Number(n) if (n - 84.0).abs() < f64::EPSILON));
    }

    #[test]
    fn test_console_exists() {
        let mut runtime = JsRuntime::new().unwrap();
        assert!(runtime.has_global("console"));
    }

    #[test]
    fn test_console_log() {
        let mut runtime = JsRuntime::new().unwrap();

        // Should not error
        runtime.evaluate_script("console.log('test')").unwrap();
    }

    #[test]
    fn test_timer_scheduling() {
        let mut runtime = JsRuntime::new().unwrap();

        let id1 = runtime.set_timeout("console.log('timeout')", 100);
        let id2 = runtime.set_interval("console.log('interval')", 50);

        assert_ne!(id1, id2);

        let timers = runtime.get_due_timers();
        assert_eq!(timers.len(), 2);

        runtime.clear_timer(id1);
        let timers = runtime.get_due_timers();
        assert_eq!(timers.len(), 1);
    }

    #[test]
    fn past_the_execution_deadline_a_host_call_unwinds_script_that_cannot_catch_it() {
        let mut runtime = JsRuntime::new().unwrap();
        let calls = std::rc::Rc::new(std::cell::Cell::new(0u32));
        let seen = calls.clone();
        runtime
            .register_host_function(
                "host",
                0,
                Box::new(move |_| {
                    seen.set(seen.get() + 1);
                    JsValue::Undefined
                }),
            )
            .unwrap();
        runtime
            .evaluate_script("var reached = [], caught = false;")
            .unwrap();
        let spin = "[1, 2, 3].forEach(function (n) { try { host(); } catch (e) { caught = true; } reached.push(n); });";

        // No deadline, and one that has not come: the host answers.
        runtime.evaluate_script(spin).unwrap();
        runtime.set_execution_deadline(Some(std::time::Instant::now() + Duration::from_secs(60)));
        runtime.evaluate_script(spin).unwrap();
        assert_eq!(calls.get(), 6);
        assert!(!runtime.take_deadline_hit());

        // Past it: the first host call ends the script, through the
        // `forEach` and the `try`, before the host function runs.
        runtime.set_execution_deadline(Some(std::time::Instant::now()));
        assert!(runtime.evaluate_script(spin).is_err());
        assert_eq!(calls.get(), 6);
        assert!(runtime.take_deadline_hit());
        assert!(!runtime.take_deadline_hit());

        // The stop comes where script next calls the host, and says how
        // late that was: this script computes for a while first.
        runtime.set_execution_deadline(Some(std::time::Instant::now()));
        assert_eq!(runtime.take_deadline_overrun(), None);
        let busy = "var t = Date.now(); [1].forEach(function () { while (Date.now() - t < 30) {} host(); });";
        assert!(runtime.evaluate_script(busy).is_err());
        let late = runtime.take_deadline_overrun().expect("the stop reports how late it came");
        // `Date.now()` counts whole milliseconds, so the 30 ms loop is a
        // little under 30 ms of wall clock.
        assert!(late >= Duration::from_millis(20), "{late:?}");
        assert_eq!(runtime.take_deadline_overrun(), None);
        assert!(runtime.take_deadline_hit());

        // Lifted: the runtime runs script again, and nothing was caught.
        runtime.set_execution_deadline(None);
        let result = runtime.evaluate_script("host(); caught === false && reached.length === 6").unwrap();
        assert!(matches!(result, JsValue::Boolean(true)), "{result:?}");
        assert_eq!(calls.get(), 7);
    }

    #[test]
    fn test_function_execution() {
        let mut runtime = JsRuntime::new().unwrap();

        runtime
            .evaluate_script("function add(a, b) { return a + b; }")
            .unwrap();
        let result = runtime.evaluate_script("add(2, 3)").unwrap();
        assert!(matches!(result, JsValue::Number(n) if (n - 5.0).abs() < f64::EPSILON));
    }

    #[test]
    fn test_object_creation() {
        let mut runtime = JsRuntime::new().unwrap();

        let result = runtime.evaluate_script("({ name: 'test' })").unwrap();
        assert!(matches!(result, JsValue::Object));
    }

    #[test]
    fn test_array_creation() {
        let mut runtime = JsRuntime::new().unwrap();

        let result = runtime.evaluate_script("[1, 2, 3]").unwrap();
        assert!(matches!(result, JsValue::Array));
    }

    #[test]
    fn a_runaway_loop_throws_instead_of_hanging() {
        let mut runtime = JsRuntime::new().unwrap();
        runtime.set_loop_iteration_limit(10_000);
        let result = runtime.evaluate_script("try { while (true) {} } catch (e) {} 'caught'");
        assert!(result.is_err(), "the limit must not be catchable: {result:?}");
        // The runtime is still usable afterwards.
        let after = runtime.evaluate_script("1 + 1").unwrap();
        assert!(matches!(after, JsValue::Number(n) if n == 2.0));
    }

    #[test]
    fn promise_reactions_run() {
        let mut runtime = JsRuntime::new().unwrap();
        runtime
            .evaluate_script("var done = false; Promise.resolve().then(function() { done = true; });")
            .unwrap();
        let done = runtime.evaluate_script("done").unwrap();
        assert!(matches!(done, JsValue::Boolean(true)));
    }

    #[test]
    fn a_runaway_microtask_chain_throws_instead_of_hanging() {
        let mut runtime = JsRuntime::new().unwrap();
        runtime.set_max_job_iterations(500);
        let result = runtime.evaluate_script("function again() { Promise.resolve().then(again); } again();");
        assert!(result.is_err(), "runaway microtask chain must error instead of hanging: {result:?}");
        let err_msg = result.unwrap_err().to_string();
        assert!(err_msg.contains("Job queue") || err_msg.contains("limit"), "error must mention limit: {err_msg}");
        // The runtime is still usable afterwards.
        let after = runtime.evaluate_script("1 + 1").unwrap();
        assert!(matches!(after, JsValue::Number(n) if n == 2.0));
    }

    #[test]
    fn strict_mode_in_config_is_respected() {
        let mut strict_rt = JsRuntime::with_config(JsRuntimeConfig {
            strict_mode: true,
            ..Default::default()
        }).unwrap();
        let result = strict_rt.evaluate_script("undeclaredVar = 42;");
        assert!(result.is_err(), "assignment to undeclared variable must fail in strict mode");

        let mut non_strict_rt = JsRuntime::with_config(JsRuntimeConfig {
            strict_mode: false,
            ..Default::default()
        }).unwrap();
        let result2 = non_strict_rt.evaluate_script("undeclaredVar = 42;");
        assert!(result2.is_ok(), "assignment to undeclared variable succeeds in non-strict mode");
    }

    #[test]
    fn job_timeout_in_config_is_respected() {
        let mut runtime = JsRuntime::with_config(JsRuntimeConfig {
            timeout: Some(Duration::from_millis(20)),
            max_job_iterations: 1_000_000,
            ..Default::default()
        }).unwrap();
        // Infinite recursion with timeout
        let result = runtime.evaluate_script("function loop() { Promise.resolve().then(loop); } loop();");
        assert!(result.is_err(), "must timeout rather than hanging");
        let err = result.unwrap_err().to_string();
        assert!(err.contains("timeout") || err.contains("limit"), "must report timeout or limit: {err}");
        // Runtime remains usable
        let after = runtime.evaluate_script("40 + 2").unwrap();
        assert!(matches!(after, JsValue::Number(n) if n == 42.0));
    }

    #[test]
    fn host_functions_take_and_return_primitives() {
        let mut runtime = JsRuntime::new().unwrap();
        runtime
            .register_host_function(
                "__host_echo",
                2,
                Box::new(|args| match args {
                    [JsValue::String(s), JsValue::Number(n)] => {
                        JsValue::String(format!("{s}:{n}"))
                    }
                    [JsValue::Object] => JsValue::Object,
                    _ => JsValue::Null,
                }),
            )
            .unwrap();
        let echoed = runtime.evaluate_script("__host_echo('a', 2)").unwrap();
        assert!(matches!(echoed, JsValue::String(s) if s == "a:2"));
        let none = runtime.evaluate_script("__host_echo()").unwrap();
        assert!(matches!(none, JsValue::Null));
        // A non-primitive return reaches script as undefined.
        let object = runtime.evaluate_script("typeof __host_echo({})").unwrap();
        assert!(matches!(object, JsValue::String(s) if s == "undefined"));
    }

    #[test]
    fn test_error_handling() {
        let mut runtime = JsRuntime::new().unwrap();

        let result = runtime.evaluate_script("nonexistent.property");
        assert!(result.is_err());
    }

    #[test]
    fn console_handler_receives_flushed_logs_without_recursion() {
        let mut runtime = JsRuntime::new().unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));
        let recv_clone = received.clone();
        runtime.set_console_handler(Box::new(move |level, msg, _at, _stack| {
            recv_clone.lock().unwrap().push((format!("{level:?}"), msg.to_string()));
        }));

        runtime.evaluate_script("console.log('hello', 'world'); console.warn('caution');").unwrap();

        let logs = received.lock().unwrap().clone();
        assert_eq!(logs.len(), 2);
        assert_eq!(logs[0], ("Log".to_string(), "hello world".to_string()));
        assert_eq!(logs[1], ("Warn".to_string(), "caution".to_string()));

        // Subsequent script evaluation only delivers new logs (buffer was flushed)
        runtime.evaluate_script("console.error('oops');").unwrap();
        let logs2 = received.lock().unwrap().clone();
        assert_eq!(logs2.len(), 3);
        assert_eq!(logs2[2], ("Error".to_string(), "oops".to_string()));
    }

    /// When each console call reached the handler, and its line.
    fn timed_handler(runtime: &mut JsRuntime) -> Arc<Mutex<Vec<(std::time::Instant, String)>>> {
        let got = Arc::new(Mutex::new(Vec::new()));
        let sink = got.clone();
        runtime.set_console_handler(Box::new(move |_level, msg, _at, _stack| {
            sink.lock().unwrap().push((std::time::Instant::now(), msg.to_string()));
        }));
        got
    }

    const SPIN_300_MS: &str = "console.log('first'); \
        const t = Date.now(); while (Date.now() - t < 300) {} \
        console.log('second');";

    #[test]
    fn a_live_console_call_reaches_the_handler_while_the_script_runs() {
        // T6d: the calls were held until the script ended, so a panel saw
        // nothing of a long script's console until it was over.
        let mut runtime = JsRuntime::new().unwrap();
        let got = timed_handler(&mut runtime);
        runtime.set_console_live(Some(Box::new(|| true)));
        runtime.evaluate_script(SPIN_300_MS).unwrap();
        let got = got.lock().unwrap().clone();
        let lines: Vec<_> = got.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(lines, ["first", "second"]);
        let gap = got[1].0 - got[0].0;
        assert!(gap >= std::time::Duration::from_millis(250), "'first' came with the flush: {gap:?} apart");
    }

    #[test]
    fn with_live_off_the_calls_still_wait_for_the_flush() {
        let mut runtime = JsRuntime::new().unwrap();
        let got = timed_handler(&mut runtime);
        runtime.set_console_live(Some(Box::new(|| false)));
        runtime.evaluate_script(SPIN_300_MS).unwrap();
        let got = got.lock().unwrap().clone();
        let lines: Vec<_> = got.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(lines, ["first", "second"]);
        // Handed over live, 'first' would come a whole spin (300 ms) early.
        assert!(got[1].0 - got[0].0 < std::time::Duration::from_millis(250), "not handed over together");
    }

    #[test]
    fn live_calls_go_to_the_handler_set_last_whatever_the_order() {
        // #810 R1 nit 1: the live delivery took the handlers set when
        // `set_console_live` ran, so a handler set after it got only the
        // flushed calls.
        let mut runtime = JsRuntime::new().unwrap();
        runtime.set_console_live(Some(Box::new(|| true)));
        let first = timed_handler(&mut runtime);
        let got = timed_handler(&mut runtime);
        runtime.evaluate_script(SPIN_300_MS).unwrap();
        assert!(first.lock().unwrap().is_empty(), "a replaced handler got calls");
        let got = got.lock().unwrap().clone();
        assert_eq!(got.len(), 2);
        let gap = got[1].0 - got[0].0;
        assert!(gap >= std::time::Duration::from_millis(250), "'first' came with the flush: {gap:?} apart");
    }

    #[test]
    fn calls_held_past_the_live_cap_are_counted_while_the_script_hangs() {
        // #810 review: a hot loop past the cap, then a hang. The held calls
        // wait for the script's end, and nothing outside the page could see
        // that any were waiting.
        let mut runtime = JsRuntime::new().unwrap();
        let got = timed_handler(&mut runtime);
        runtime.set_console_live(Some(Box::new(|| true)));
        let held = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        runtime.set_console_held_counter(Some(held.clone()));
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader = {
            let (held, got, done) = (held.clone(), got.clone(), done.clone());
            std::thread::spawn(move || {
                let mut last = None;
                while !done.load(std::sync::atomic::Ordering::SeqCst) {
                    // Count, delivered, count again: a flush landing between
                    // the reads changes the count, and the pair is skipped.
                    let n = held.load(std::sync::atomic::Ordering::SeqCst);
                    let delivered = got.lock().unwrap().len();
                    if n > 0 && held.load(std::sync::atomic::Ordering::SeqCst) == n {
                        last = Some((n, delivered));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                last
            })
        };
        runtime
            .evaluate_script(
                "for (let i = 0; i < 300; i++) console.log(i); \
                 const t = Date.now(); while (Date.now() - t < 500) {}",
            )
            .unwrap();
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        let (n, delivered) = reader.join().unwrap().expect("no held call was ever counted");
        assert_eq!(n + delivered, 300, "held {n} + delivered {delivered}");
        assert_eq!(held.load(std::sync::atomic::Ordering::Relaxed), 0, "the flush left a count");
        assert_eq!(got.lock().unwrap().len(), 300);
    }

    #[test]
    fn a_reader_arriving_mid_script_gets_each_call_once_in_order() {
        // T6 R1 condition 4: decided per call. Calls held before the reader
        // came go first, and the flush at the end repeats none of them.
        let mut runtime = JsRuntime::new().unwrap();
        let got = timed_handler(&mut runtime);
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = asked.clone();
        // Off for the first two calls, on from the third.
        runtime.set_console_live(Some(Box::new(move || n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 2)));
        runtime
            .evaluate_script("console.log('a'); console.log('b'); console.log('c'); console.log('d');")
            .unwrap();
        let lines: Vec<_> = got.lock().unwrap().iter().map(|(_, l)| l.clone()).collect();
        assert_eq!(lines, ["a", "b", "c", "d"]);
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 4, "not asked once per call");
    }

    #[test]
    fn a_hot_loop_is_capped_and_says_how_many_were_dropped() {
        let mut runtime = JsRuntime::new().unwrap();
        let got = timed_handler(&mut runtime);
        runtime.set_console_live(Some(Box::new(|| true)));
        runtime.evaluate_script("for (let i = 0; i < 3000; i++) console.log(i);").unwrap();
        let lines: Vec<_> = got.lock().unwrap().iter().map(|(_, l)| l.clone()).collect();
        let notes: Vec<_> = lines.iter().filter(|l| l.contains("console calls dropped")).collect();
        assert!(!notes.is_empty(), "no dropped line");
        let dropped: usize = notes.iter().map(|l| l.split(' ').next().unwrap().parse::<usize>().unwrap()).sum();
        assert_eq!(lines.len() - notes.len() + dropped, 3000, "calls lost without a count");
        assert!(dropped > 0, "not capped");
        assert!(notes.iter().all(|l| l.ends_with("; console rate cap)")), "the dropped line names no cause: {notes:?}");
        // The newest calls are the ones kept.
        assert_eq!(lines.last().map(String::as_str), Some("2999"));
    }

    /// Every member of the WHATWG Console namespace is a function. A page
    /// that calls one the engine lacked threw "not a callable function" and
    /// lost the rest of its code: squarespace's homepage bundle calls
    /// `console.table(t)` while it boots and never mounted its app.
    #[test]
    fn every_console_namespace_member_is_a_function() {
        let mut runtime = JsRuntime::new().unwrap();
        let missing = runtime
            .evaluate_script(
                "['assert', 'clear', 'count', 'countReset', 'debug', 'dir', 'dirxml', 'error', 'group',
                  'groupCollapsed', 'groupEnd', 'info', 'log', 'table', 'time', 'timeEnd', 'timeLog',
                  'trace', 'warn'].filter(function (m) { return typeof console[m] !== 'function'; }).join(' ')",
            )
            .unwrap();
        assert!(matches!(&missing, JsValue::String(m) if m.is_empty()), "missing console members: {missing:?}");
        let after = runtime
            .evaluate_script_named(
                "var t = {location: 'https://a.test/', lang: 'en'};\nconsole.table(t);\nvar booted = true;\nbooted",
                "inline#1",
            )
            .unwrap();
        assert!(matches!(after, JsValue::Boolean(true)), "{after:?}");
    }

    /// What each member prints, as the Console standard's printer gets it:
    /// `table` and `dir` print their data, `assert` prints only when its
    /// condition is false, `count` and `time` keep per-label state, and
    /// `group` prints its label.
    #[test]
    fn console_namespace_members_print_as_the_standard_says() {
        let mut runtime = JsRuntime::new().unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));
        let recv_clone = received.clone();
        runtime.set_console_handler(Box::new(move |level, msg, _at, _stack| {
            recv_clone.lock().unwrap().push((format!("{level:?}"), msg.to_string()));
        }));
        runtime
            .evaluate_script(
                "console.table([1, 2], ['a']); console.dir('d', 'ignored'); console.dirxml('x', 1);
                 console.assert(true, 'never'); console.assert(false, 'bad', 2); console.assert(0, {}); console.assert(false);
                 console.count(); console.count(); console.count('k'); console.countReset(); console.count();
                 console.group('g'); console.groupCollapsed(); console.groupEnd(); console.clear();
                 console.trace('tr');
                 console.time('t'); console.timeLog('t', 'mid'); console.timeEnd('t'); console.timeEnd('t');",
            )
            .unwrap();
        let lines = received.lock().unwrap().clone();
        let fixed: Vec<(&str, &str)> = lines[..13].iter().map(|(l, m)| (l.as_str(), m.as_str())).collect();
        assert_eq!(
            fixed,
            vec![
                ("Log", "[object Array]"),
                ("Log", "d"),
                ("Log", "x 1"),
                ("Error", "Assertion failed: bad 2"),
                ("Error", "Assertion failed [object Object]"),
                ("Error", "Assertion failed"),
                ("Info", "default: 1"),
                ("Info", "default: 2"),
                ("Info", "k: 1"),
                ("Info", "default: 1"),
                ("Log", "g"),
                ("Log", "tr"),
                ("Info", lines[12].1.as_str()),
            ]
        );
        assert_eq!(lines.len(), 15, "{lines:?}");
        assert_eq!(lines[14], ("Warn".to_string(), "Timer 't' does not exist".to_string()));
        let (log_line, end_line) = (&lines[12].1, &lines[13].1);
        assert!(log_line.starts_with("t: ") && log_line.ends_with("ms mid"), "{log_line}");
        assert!(end_line.starts_with("t: ") && end_line.ends_with("ms"), "{end_line}");
        assert_eq!(lines[13].0, "Info");
    }

    #[test]
    fn console_calls_carry_the_named_scripts_position() {
        let mut runtime = JsRuntime::new().unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));
        let recv_clone = received.clone();
        runtime.set_console_handler(Box::new(move |_level, msg, at, _stack| {
            recv_clone.lock().unwrap().push((msg.to_string(), at.cloned()));
        }));
        runtime
            .evaluate_script_named("var a = 1;\nfunction f() {\n  console.log('in f');\n}\nf();", "inline#4")
            .unwrap();
        // Unnamed: no position.
        runtime.evaluate_script("console.log('anonymous')").unwrap();
        let logs = received.lock().unwrap().clone();
        assert_eq!(
            logs,
            vec![
                (
                    "in f".to_string(),
                    Some(ScriptPosition { path: "inline#4".into(), line: 3, column: 11 })
                ),
                ("anonymous".to_string(), None),
            ]
        );
    }

    #[test]
    fn a_named_script_names_itself_in_its_errors() {
        let mut runtime = JsRuntime::new().unwrap();
        let err = runtime.evaluate_script_named("1;\n  null.x;", "inline#2").unwrap_err();
        assert!(err.to_string().contains("(inline#2:2:"), "{err}");
    }

    #[test]
    fn script_source_is_kept_only_while_capture_is_on() {
        let mut runtime = JsRuntime::new().unwrap();
        runtime.evaluate_script_named("var box = {};\nbox.missing(1);\n", "inline#1").ok();
        assert!(runtime.script_source("inline#1").is_none());
        runtime.set_capture_script_sources(true);
        runtime.evaluate_script_named("var box = {};\nbox.missing(1);\n", "inline#2").ok();
        let kept = runtime.script_source("inline#2").expect("captured");
        assert!(kept.contains("box.missing(1)"), "{kept}");
        assert!(runtime.script_source("inline#1").is_none(), "scripts from before capture stay unstored");
        runtime.set_capture_script_sources(false);
        assert!(runtime.script_source("inline#2").is_none());
    }

    /// A thrown value that is not an error is described (`[object Object]`,
    /// the string itself), never pretty-printed with its properties, and
    /// keeps its frames; an error-like object (a prototype of
    /// `Error.prototype`) keeps its name and message.
    #[test]
    fn a_thrown_non_error_is_described_not_printed() {
        let mut runtime = JsRuntime::new().unwrap();
        let err = runtime
            .evaluate_script_named("1;\nthrow {user: 'a', token: 'SECRET'};", "inline#1")
            .unwrap_err()
            .to_string();
        assert!(err.contains("[object Object]\n    at <main> (inline#1:2:"), "{err}");
        assert!(!err.contains("SECRET"), "{err}");
        let err = runtime.evaluate_script_named("throw 'plain';", "inline#2").unwrap_err().to_string();
        assert!(err.contains("plain\n    at <main> (inline#2:1:"), "{err}");
        let err = runtime
            .evaluate_script_named(
                "function D(m, n) { this.message = m; this.name = n; }\nD.prototype = Object.create(Error.prototype);\nthrow new D('no', 'NotSupportedError');",
                "inline#3",
            )
            .unwrap_err()
            .to_string();
        assert!(err.contains("NotSupportedError: no\n    at <main> (inline#3:3:"), "{err}");
    }

    #[test]
    fn unhandled_rejections_are_reported_only_when_tracked_and_unhandled() {
        let mut runtime = JsRuntime::new().unwrap();
        runtime.evaluate_script("Promise.reject(new Error('untracked'));").unwrap();
        assert!(runtime.take_error_reports().is_empty());

        runtime.set_error_reports(true, false);
        runtime
            .evaluate_script_named(
                "Promise.reject(new TypeError('lost'));\nPromise.reject(1).catch(function () {});\nvar late = Promise.reject('late'); late.then(null, function () {});",
                "inline#1",
            )
            .unwrap();
        let rejections = runtime.take_error_reports();
        assert_eq!(rejections.len(), 1, "{rejections:?}");
        let r = &rejections[0];
        assert_eq!((r.value, r.name, r.message.as_deref(), r.message_len, r.rejection), ("error", Some("TypeError"), None, Some(4), true));
        assert_eq!(r.frames, vec![ScriptPosition { path: "inline#1".into(), line: 1, column: 16 }]);
        assert!(runtime.take_error_reports().is_empty(), "taken once");
    }

    #[test]
    fn console_flush_handles_throwing_tostring_gracefully() {
        let mut runtime = JsRuntime::new().unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));
        let recv_clone = received.clone();
        runtime.set_console_handler(Box::new(move |_level, msg, _at, _stack| {
            recv_clone.lock().unwrap().push(msg.to_string());
        }));

        runtime
            .evaluate_script("console.log('val:', { toString() { throw new Error('boom'); } });")
            .unwrap();

        // The page's `toString` is never called: an object is its tag.
        let logs = received.lock().unwrap().clone();
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0], "val: [object Object]");
    }

    /// The line is built at the call, from the values as they are then, and
    /// none of the page's code runs: not `toString`, not a getter, not a
    /// Proxy trap, neither at the call nor when the engine drains the log.
    #[test]
    fn console_lines_run_no_page_code_and_are_built_at_the_call() {
        let mut runtime = JsRuntime::new().unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));
        let recv_clone = received.clone();
        runtime.set_console_handler(Box::new(move |_level, msg, _at, _stack| {
            recv_clone.lock().unwrap().push(msg.to_string());
        }));
        runtime
            .evaluate_script(
                "var n = 0;
                 var o = { toString() { n += 100; return 'side'; } };
                 var p = new Proxy({}, { get() { n += 1; throw new Error('trap'); } });
                 var e = new TypeError('bad thing');
                 var arr = [1, 2];
                 console.log(o, p, e, arr, Symbol('s'), 12, null, undefined, 'text', 10n);
                 arr.push(3);",
            )
            .unwrap();
        assert_eq!(
            received.lock().unwrap().clone(),
            vec!["[object Object] [object Object] TypeError: bad thing [object Array] Symbol(s) 12 null undefined text 10"]
        );
        assert_eq!(runtime.evaluate_script("n").unwrap().is_truthy(), false, "page code ran");
    }

    /// Nothing page script can reach turns redaction off or writes a line
    /// of its own: the console methods are natives, the flag and the queue
    /// live in Rust, and no prototype the page can patch is used.
    #[test]
    fn page_script_cannot_switch_redaction_off_or_forge_console_lines() {
        let mut runtime = JsRuntime::new().unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));
        let recv_clone = received.clone();
        runtime.set_console_handler(Box::new(move |_level, msg, _at, _stack| {
            recv_clone.lock().unwrap().push(msg.to_string());
        }));
        runtime.set_console_redaction(true);
        runtime
            .evaluate_script(
                "var secret = 'SECRET';
                 try { console.__rustkit_capture(false); } catch (e) {}
                 try { console._logs.push({level: 'error', msg: 'FORGED'}); } catch (e) {}
                 console._flush = function () { return [{level: 'error', msg: 'FORGED'}]; };
                 __rustkit_console_format = function () { return 'FORGED'; };
                 Function.prototype.apply = function () { return 'FORGED'; };
                 Array.prototype.push = function () { return 0; };
                 Array.from = function () { return ['FORGED']; };
                 JSON.stringify = function () { return 'FORGED'; };
                 String = function () { return 'FORGED'; };
                 Object.prototype[Symbol.toPrimitive] = function () { return 'FORGED'; };
                 Object.defineProperty(Object.prototype, 'msg', { get: function () { return 'FORGED'; } });
                 console.log(secret, 1);",
            )
            .unwrap();
        assert_eq!(received.lock().unwrap().clone(), vec!["<string len=6> <number>"]);
    }

    /// A shape handler gets each call's types and lengths while the console
    /// handler keeps the text, for the same calls in the same order.
    #[test]
    fn a_shape_handler_gets_shapes_beside_the_text_line() {
        let mut runtime = JsRuntime::new().unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));
        let texts = received.clone();
        runtime.set_console_handler(Box::new(move |_level, msg, _at, _stack| {
            texts.lock().unwrap().push(format!("text {msg}"));
        }));
        let shapes = received.clone();
        runtime.set_console_shape_handler(Box::new(move |_level, msg, _at, _stack| {
            shapes.lock().unwrap().push(format!("shape {msg}"));
        }));
        runtime.evaluate_script("console.log('SECRET', 1); console.warn({a: 'SECRET'});").unwrap();
        assert_eq!(
            received.lock().unwrap().clone(),
            vec!["text SECRET 1", "shape <string len=6> <number>", "text [object Object]", "shape [object Object]"]
        );
    }

    /// A page that logs without end holds at most 1024 lines between flushes.
    #[test]
    fn console_lines_waiting_for_a_flush_are_bounded() {
        let mut runtime = JsRuntime::new().unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));
        let recv_clone = received.clone();
        runtime.set_console_handler(Box::new(move |_level, msg, _at, _stack| {
            recv_clone.lock().unwrap().push(msg.to_string());
        }));
        let module = runtime.begin_module("https://a.test/m.js", "for (let i = 0; i < 5000; i++) console.log(i);");
        assert!(module.is_ok());
        let _ = runtime.poll_module(&module.unwrap());
        runtime.flush_console();
        let lines = received.lock().unwrap().clone();
        // The 1024 newest, after a line counting the rest (T6d).
        assert_eq!(lines.len(), 1 + 1024);
        assert_eq!(lines[0], "3976 console calls dropped (more than 1024 held)");
        assert_eq!(lines.last().map(String::as_str), Some("4999"));
    }

    /// Code with no named script of its own (`eval`) has no position; the
    /// caller's position is not passed off as its.
    #[test]
    fn a_console_call_from_eval_code_has_no_position() {
        let mut runtime = JsRuntime::new().unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));
        let recv_clone = received.clone();
        runtime.set_console_handler(Box::new(move |_level, msg, at, _stack| {
            recv_clone.lock().unwrap().push((msg.to_string(), at.cloned()));
        }));
        runtime.evaluate_script_named("1;\neval(\"console.log('in eval')\");", "inline#1").unwrap();
        assert_eq!(received.lock().unwrap().clone(), vec![("in eval".to_string(), None)]);
    }

    /// A rejection's reason is described without its `toString` or a
    /// `stack` getter of the page's.
    #[test]
    fn describing_a_rejection_runs_no_page_code() {
        let mut runtime = JsRuntime::new().unwrap();
        runtime.set_error_reports(true, true);
        runtime
            .evaluate_script_named(
                "var n = 0;
                 Promise.reject({ toString() { n += 1; return 'x'; } });
                 var e = new Error('plain');
                 Object.defineProperty(e, 'stack', { get() { n += 10; return 'fake'; } });
                 Object.defineProperty(e, 'name', { get() { n += 100; return 'Fake'; } });
                 Promise.reject(e);",
                "inline#1",
            )
            .unwrap();
        let rejections = runtime.take_error_reports();
        assert_eq!(rejections.len(), 2);
        assert_eq!((rejections[0].value, rejections[0].message.as_deref()), ("object", None));
        assert_eq!((rejections[1].name, rejections[1].message.as_deref()), (Some("Error"), Some("plain")));
        assert_eq!(rejections[1].frames.first().map(|f| f.line), Some(3), "the stack is where the error was made: {rejections:?}");
        assert_eq!(runtime.evaluate_script("n").unwrap().is_truthy(), false, "page code ran");
    }

    /// One function declared in `eval` code, which throws after a console
    /// call, called from the page's script `inline#1`: the error's frames
    /// and whether it is located, and the console call's position.
    fn eval_declared_throw(declare: &str, call: &str) -> (Vec<ScriptPosition>, bool, Option<ScriptPosition>) {
        let mut runtime = JsRuntime::new().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        runtime.set_console_handler(Box::new(move |_level, _msg, at, _stack| sink.lock().unwrap().push(at.cloned())));
        runtime.set_error_reports(true, false);
        let body = "{ console.log(\"c\"); throw new Error(\"x\"); }";
        let script = format!("1;\neval('{}');\n{call};", declare.replace("BODY", body));
        assert!(runtime.evaluate_script_named(&script, "inline#1").is_err());
        let reports = runtime.take_error_reports();
        assert_eq!(reports.len(), 1, "{script}: {reports:?}");
        let console = seen.lock().unwrap().clone();
        assert_eq!(console.len(), 1, "{script}");
        (reports[0].frames.clone(), reports[0].located, console[0].clone())
    }

    /// A function's name is the page's (a declaration, a literal or
    /// computed key, `Object.defineProperty(f, 'name')`): whether its error
    /// and console call have a place, and which, never depends on it. A
    /// function `eval` code declared has no script of its own whatever it
    /// is called, so neither is given its caller's position.
    #[test]
    fn a_page_chosen_function_name_never_decides_a_place() {
        let ordinary = eval_declared_throw("function gg() BODY", "gg()");
        assert_eq!(ordinary, (vec![ScriptPosition { path: "inline#1".into(), line: 3, column: 1 }], false, None));
        for (declare, call) in [
            ("function anonymous() BODY", "anonymous()"),
            ("var o = { \"f eval at g\": function () BODY }", "o[\"f eval at g\"]()"),
            ("var o = { \"<eval>\": function () BODY }", "o[\"<eval>\"]()"),
            ("var o = { [\"<e\" + \"val>\"]: function () BODY }", "o[\"<eval>\"]()"),
            ("var o = { [\"anony\" + \"mous\"]: function () BODY }", "o.anonymous()"),
            ("function h() BODY Object.defineProperty(h, \"name\", { value: \"<eval>\" })", "h()"),
            ("function h() BODY Object.defineProperty(h, \"name\", { value: \"anonymous\" })", "h()"),
        ] {
            let (frames, located, console) = eval_declared_throw(declare, call);
            assert_eq!((frames.len(), located, console), (1, false, None), "{declare}");
            assert_eq!((frames[0].path.as_str(), frames[0].line), ("inline#1", 3), "{declare}");
        }
    }

    /// The same names on functions a page script declared: located where
    /// they throw, like any other.
    #[test]
    fn a_page_function_named_like_engine_code_is_located_where_it_throws() {
        for (declare, call) in [
            ("function gg() BODY", "gg()"),
            ("function anonymous() BODY", "anonymous()"),
            ("var o = { \"f eval at g\": function () BODY }", "o[\"f eval at g\"]()"),
            ("var o = { \"<eval>\": function () BODY }", "o[\"<eval>\"]()"),
            ("function h() BODY Object.defineProperty(h, \"name\", { value: \"<eval>\" })", "h()"),
        ] {
            let mut runtime = JsRuntime::new().unwrap();
            let seen = Arc::new(Mutex::new(Vec::new()));
            let sink = seen.clone();
            runtime.set_console_handler(Box::new(move |_level, _msg, at, _stack| sink.lock().unwrap().push(at.cloned())));
            runtime.set_error_reports(true, false);
            let body = "{\nconsole.log('c');\n  throw new Error('x'); }";
            let script = format!("{};\n{call};", declare.replace("BODY", body));
            assert!(runtime.evaluate_script_named(&script, "inline#1").is_err());
            let reports = runtime.take_error_reports();
            assert!(reports[0].located, "{declare}: {reports:?}");
            assert_eq!(reports[0].frames[0], ScriptPosition { path: "inline#1".into(), line: 3, column: 9 }, "{declare}");
            let console = seen.lock().unwrap().clone();
            assert_eq!(console, vec![Some(ScriptPosition { path: "inline#1".into(), line: 2, column: 9 })], "{declare}");
        }
    }

    /// `eval` code and a function built by `new Function` are in no script
    /// of their own: no place, never their caller's.
    #[test]
    fn eval_and_new_function_code_have_no_place() {
        for script in ["1;\neval('console.log(1); null.q');", "1;\nvar f = new Function('console.log(1); null.q');\nf();"] {
            let mut runtime = JsRuntime::new().unwrap();
            let seen = Arc::new(Mutex::new(Vec::new()));
            let sink = seen.clone();
            runtime.set_console_handler(Box::new(move |_level, _msg, at, _stack| sink.lock().unwrap().push(at.cloned())));
            runtime.set_error_reports(true, false);
            assert!(runtime.evaluate_script_named(script, "inline#1").is_err());
            let reports = runtime.take_error_reports();
            assert_eq!(reports.len(), 1, "{script}");
            assert!(!reports[0].located, "{script}: {reports:?}");
            assert_eq!(reports[0].frames.first().map(|f| f.line), Some(2 + script.matches("new Function").count() as u32), "{script}");
            assert_eq!(seen.lock().unwrap().clone(), vec![None], "{script}");
        }
    }

    /// The embedder's own scripts are passed over by where they are, not
    /// by what their functions are called: an error a function of theirs
    /// throws is placed at the page's call, whatever the function's name.
    #[test]
    fn the_embedders_own_frames_are_passed_over_whatever_their_name() {
        for name in ["glueThrow", "anonymous"] {
            let mut runtime = JsRuntime::new().unwrap();
            runtime
                .evaluate_with_host(&format!("globalThis.{name}Fn = function {name}() {{ throw new TypeError('g'); }};"))
                .unwrap();
            runtime.evaluate_script("globalThis.pathlessFn = function anonymous() { null.q; };").unwrap();
            runtime.set_error_reports(true, false);
            for callee in [format!("{name}Fn"), "pathlessFn".to_string()] {
                assert!(runtime.evaluate_script_named(&format!("1;\n  {callee}();"), "inline#1").is_err());
                let reports = runtime.take_error_reports();
                assert!(reports[0].located, "{name} {callee}: {reports:?}");
                assert_eq!((reports[0].frames[0].line, reports[0].frames[0].column), (2, 3), "{callee}");
            }
        }
    }
}
