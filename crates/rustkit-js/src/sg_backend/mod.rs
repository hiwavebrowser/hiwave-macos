//! Striped Gorilla (`sg-*`) backend for [`crate::JsRuntime`], enabled via Cargo feature `sg`.

pub(crate) mod console;
pub mod convert;
pub(crate) mod counters;
mod events;
mod host;
mod module;

pub use convert::PixelSlot;

use self::convert::{format_halt, from_sg_value, to_sg_value, Blobs, Stash, SystemClock};
use self::events::{build_report, describe_value, format_error_with_frames, notify_rejections, SgDiag};
use self::host::{
    create_host_object, dispatch_registered, html_dda_native, install_console, script_runner_native, Callback,
    SgHostState,
};
use crate::limits::ExecutionDeadline;
use crate::types::{
    ConsoleHandler, ConsoleLive, ErrorReport, GroupFunction, HandleFunction, HostFunctionWithCaller,
    HostFunctionWithStack, JsError, JsValue, KeptFunction, RealmId, ScriptPosition, SCRIPT_THREAD_STACK_SIZE,
};
use crate::module_rules::{FetchedModule, ModuleHandle, ModuleState, WantedModule};
use crate::{Modal, ScriptFilter, SyncNet};
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::DecodePaddingMode;
use base64::Engine as _;
use sg_bytecode::{compile_script, CompileError};
use sg_store::HeapStore;
use sg_vm::{intrinsic, Attrs, ErrorKind, Halt, Persistent, ScriptOrigin, ThrowSite, Vm};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;

const HOST_FN_CAP: usize = 256;
pub(crate) const COMPILE_STACK: usize = SCRIPT_THREAD_STACK_SIZE / 2;

thread_local! {
    static SG_COLLECTORS: RefCell<Vec<sg_store::CollectHandle>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn collect_thread_heaps() -> u64 {
    let live: Vec<sg_store::CollectHandle> = SG_COLLECTORS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(sg_store::CollectHandle::is_alive);
        list.clone()
    });
    let mut total = 0u64;
    for handle in live {
        if let Some(bytes) = handle.collect() {
            total = total.saturating_add(bytes);
        }
    }
    total
}

const B64_LOOSE: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

pub(super) struct JobBudget {
    pub(super) limit: u64,
    pub(super) timeout: Option<std::time::Duration>,
}

impl JobBudget {
    fn drain(&self, vm: &Vm<HeapStore>, deadline: &ExecutionDeadline, explicit: bool) -> Result<(), String> {
        let timer = self.timeout.map(|limit| (std::time::Instant::now(), limit));
        let mut left = self.limit;
        let mut stopped = None;
        let result = vm.run_jobs_while(|| {
            if left == 0 {
                stopped = Some("Job queue iteration limit exceeded");
                return false;
            }
            if timer.is_some_and(|(start, limit)| start.elapsed() >= limit) {
                stopped = Some("Job queue execution timeout exceeded");
                return false;
            }
            left -= 1;
            true
        });
        let _ = vm.end_of_turn();
        vm.release_finalized();
        match result {
            Err(Halt::Interrupted) => {
                if let Some(reason) = stopped {
                    return Err(reason.into());
                }
                deadline.hit.set(true);
                crate::limits::note_deadline_trip();
                Err("Script execution interrupted".into())
            }
            // Only explicit drains report an ordinary job exception to their caller.
            Err(h) if explicit => Err(format_halt(vm, h)),
            _ => Ok(()),
        }
    }
}

pub(crate) struct SgRuntime {
    pub(super) jobs: JobBudget,
    vm: Vm<HeapStore>,
    realms: Vec<Option<sg_vm::RealmId>>,
    current_realm: RealmId,
    shared: Persistent,
    realm_hosts: Vec<Option<Persistent>>,
    host_fns: HashMap<usize, HashMap<Box<str>, (Persistent, u64)>>,
    host_fn_uses: u64,
    host_compiles: u64,
    shared_scripts: HashMap<Box<str>, Rc<sg_bytecode::Function>>,
    embedder_parses: u64,
    total_parses: Rc<Cell<u64>>,
    prev_units: Cell<u64>,
    prev_ops: RefCell<Vec<u64>>,
    prev_gc: Cell<(u64, u64, u64, u64)>,
    kept: Vec<Persistent>,
    kept_owner: u64,
    pub(crate) byte_stash: Stash,
    pub(crate) pixel_slot: PixelSlot,
    pub(crate) blobs: Blobs,
    pub(crate) modules: Rc<RefCell<module::SgModuleHost>>,
    wasm: HashMap<usize, Rc<rustkit_wasm::SgWasmRealm>>,
    pub(crate) diag: Rc<SgDiag>,
    deadline: Rc<ExecutionDeadline>,
    locale_gen: u64,
    strict_mode: bool,
}

impl Drop for SgRuntime {
    fn drop(&mut self) {
        for (_, wasm) in self.wasm.drain() {
            wasm.release(&self.vm);
        }
        self.modules.borrow_mut().unpin_all(&self.vm);
        for handle in self.kept.drain(..) {
            self.vm.unpin(handle);
        }
        for (_, map) in self.host_fns.drain() {
            for (_, (handle, _)) in map {
                self.vm.unpin(handle);
            }
        }
        for host in self.realm_hosts.drain(..).flatten() {
            self.vm.unpin(host);
        }
        self.vm.unpin(self.shared);
    }
}

fn map_compile_err(err: CompileError) -> JsError {
    match err {
        CompileError::Syntax(msg) => JsError::ParseError(msg),
        CompileError::TooDeep => JsError::ExecutionError("Maximum call stack size exceeded".into()),
        CompileError::Unsupported(what) => JsError::ExecutionError(format!("Unsupported: {what}")),
        CompileError::TooLarge => JsError::ExecutionError("Script too large".into()),
    }
}

impl SgRuntime {
    pub(crate) fn new(
        deadline: Rc<ExecutionDeadline>,
        sync_net: SyncNet,
        modal: Modal,
        script_filter: ScriptFilter,
        kept_owner: u64,
        config: &crate::JsRuntimeConfig,
    ) -> Result<Self, JsError> {
        let store = HeapStore::new(1 << 20, 0);
        let collect_handle = store.collect_handle();
        SG_COLLECTORS.with(|cell| {
            let mut list = cell.borrow_mut();
            list.retain(sg_store::CollectHandle::is_alive);
            list.push(collect_handle);
        });
        let mut vm = Vm::new(store).map_err(|_| JsError::ExecutionError("out of memory".into()))?;
        let tracks_rejections = Rc::new(Cell::new(false));
        let diag = Rc::new(SgDiag::new(tracks_rejections.clone()));
        let (locale_gen, clock) = SystemClock::current(tracks_rejections);
        vm.set_host(Box::new(clock));
        vm.set_allow_global_names(true);
        vm.set_allow_unworded_messages(true);
        if counters::work_counters_enabled() {
            vm.set_counting(true);
        }
        sg_intl::install(&vm);
        sg_builtins::install(&vm).map_err(|h| JsError::ExecutionError(format_halt(&vm, h)))?;

        let byte_stash = Stash::default();
        let pixel_slot = PixelSlot::default();
        let blobs = Blobs::default();
        let total_parses = Rc::new(Cell::new(0u64));
        let modules = Rc::new(RefCell::new(module::SgModuleHost::default()));
        vm.set_dynamic_import(module::sg_dynamic_import);
        vm.set_host_state(SgHostState {
            callbacks: RefCell::new(HashMap::new()),
            console_state: console::SgConsoleState::default(),
            total_parses: total_parses.clone(),
            byte_stash: byte_stash.clone(),
            pixel_slot: pixel_slot.clone(),
            blobs: blobs.clone(),
            modules: modules.clone(),
            sync_net,
            modal,
            script_filter,
            deadline: deadline.clone(),
            diag: diag.clone(),
        });

        let (shared, main_host) = {
            let cx = vm.scope();
            install_console(&cx).map_err(|h| JsError::ExecutionError(format_halt(&vm, h)))?;
            let shared = cx
                .object_with(cx.null(), sg_vm::Class::Ordinary, 0)
                .map_err(|h| JsError::ExecutionError(format_halt(&vm, h)))?;
            let host = create_host_object(&cx, shared)
                .map_err(|h| JsError::ExecutionError(format_halt(&vm, h)))?;
            (cx.pin(shared), cx.pin(host))
        };

        let main_realm = vm.main_realm();
        let init_gc = {
            let c = vm.scope().store().counters();
            (c.allocations, c.allocated_bytes, c.collections_young + c.collections_old, c.bytes_traced)
        };
        diag.realm_map.borrow_mut().insert(main_realm.index() as u16, 0);
        diag.realm_hosts.borrow_mut().insert(0, main_host);
        Ok(Self {
            vm,
            realms: vec![Some(main_realm)],
            current_realm: RealmId::MAIN,
            shared,
            realm_hosts: vec![Some(main_host)],
            host_fns: HashMap::new(),
            host_fn_uses: 0,
            host_compiles: 0,
            shared_scripts: HashMap::new(),
            embedder_parses: 0,
            total_parses,
            prev_units: Cell::new(0),
            prev_ops: RefCell::new(Vec::new()),
            prev_gc: Cell::new(init_gc),
            kept: Vec::new(),
            kept_owner,
            jobs: JobBudget { limit: config.max_job_iterations, timeout: config.timeout },
            byte_stash,
            pixel_slot,
            blobs,
            modules,
            wasm: HashMap::new(),
            diag,
            deadline,
            locale_gen,
            strict_mode: config.strict_mode,
        })
    }

    fn sync_locale(&mut self) {
        if convert::locale_generation() != self.locale_gen {
            let (generation, clock) = SystemClock::current(self.diag.tracks_rejections.clone());
            self.vm.set_host(Box::new(clock));
            self.locale_gen = generation;
        }
    }

    fn current_sg_realm(&self) -> Result<sg_vm::RealmId, JsError> {
        self.realms
            .get(self.current_realm.0)
            .copied()
            .flatten()
            .ok_or_else(|| JsError::ExecutionError("the realm was dropped".into()))
    }

    fn in_current_realm<R>(&self, f: impl FnOnce(&Vm<HeapStore>) -> Result<R, JsError>) -> Result<R, JsError> {
        let realm = self.current_sg_realm()?;
        self.vm.with_realm(realm, || f(&self.vm))
    }

    fn current_host_handle(&self) -> Result<Persistent, JsError> {
        self.realm_hosts
            .get(self.current_realm.0)
            .copied()
            .flatten()
            .ok_or_else(|| JsError::ExecutionError("the realm was dropped".into()))
    }

    pub(crate) fn realm_gone(&self) -> Result<(), JsError> {
        if matches!(self.realms.get(self.current_realm.0), Some(None)) {
            return Err(JsError::ExecutionError("the realm was dropped".into()));
        }
        Ok(())
    }

    pub(crate) fn create_realm(&mut self) -> Result<RealmId, JsError> {
        let sg_id = self
            .vm
            .new_realm()
            .map_err(|h| JsError::ExecutionError(format_halt(&self.vm, h)))?;
        let setup = self.vm.with_realm(sg_id, || -> Result<Persistent, Halt> {
            sg_builtins::install(&self.vm)?;
            let cx = self.vm.scope();
            install_console(&cx)?;
            let shared = cx.pinned(self.shared)?;
            let host = create_host_object(&cx, shared)?;
            Ok(cx.pin(host))
        });
        let host = match setup {
            Ok(h) => h,
            Err(h) => {
                let msg = format_halt(&self.vm, h);
                self.vm.drop_realm(sg_id);
                return Err(JsError::ExecutionError(msg));
            }
        };
        self.realms.push(Some(sg_id));
        self.realm_hosts.push(Some(host));
        let idx = self.realms.len() - 1;
        self.diag.realm_map.borrow_mut().insert(sg_id.index() as u16, idx);
        self.diag.realm_hosts.borrow_mut().insert(idx, host);
        Ok(RealmId(idx))
    }

    pub(crate) fn enter_realm(&mut self, realm: RealmId) -> RealmId {
        let outer = self.current_realm;
        if realm.0 < self.realms.len() {
            self.current_realm = realm;
            self.diag.current_realm.set(realm.0);
        }
        outer
    }

    pub(crate) fn expose_realm_global(
        &mut self,
        holder: RealmId,
        name: &str,
        target: RealmId,
    ) -> Result<(), JsError> {
        let Some(holder_sg) = self.realms.get(holder.0).copied().flatten() else {
            return Err(JsError::ExecutionError("no such realm".into()));
        };
        let Some(target_sg) = self.realms.get(target.0).copied().flatten() else {
            return Err(JsError::ExecutionError("no such realm".into()));
        };
        self.vm
            .with_realm(holder_sg, || {
                let cx = self.vm.scope();
                let target_global = cx.realm_global(target_sg)?;
                let holder_global = cx.at(intrinsic::GLOBAL);
                cx.set(holder_global, cx.key(name)?, target_global)
            })
            .map_err(|h| JsError::ExecutionError(format_halt(&self.vm, h)))
    }

    pub(crate) fn drop_realm(&mut self, realm: RealmId) -> bool {
        if realm == RealmId::MAIN || realm == self.current_realm {
            return false;
        }
        let Some(slot) = self.realms.get_mut(realm.0) else {
            return false;
        };
        let Some(sg_id) = slot.take() else {
            return false;
        };
        if let Some(wasm) = self.wasm.remove(&realm.0) {
            wasm.release(&self.vm);
        }
        self.blobs.borrow_mut().drop_realm(realm.0);
        self.modules.borrow_mut().drop_realm(&self.vm, sg_id.index() as usize);
        self.diag.drop_realm(realm.0, sg_id);
        if let Some(state) = self.vm.host_state::<SgHostState>() {
            state.callbacks.borrow_mut().retain(|(r, _), _| *r != sg_id);
        }
        if let Some(host_slot) = self.realm_hosts.get_mut(realm.0) {
            if let Some(h) = host_slot.take() {
                self.vm.unpin(h);
            }
        }
        if let Some(fns) = self.host_fns.remove(&realm.0) {
            for (_, (handle, _)) in fns {
                self.vm.unpin(handle);
            }
        }
        self.vm.drop_realm(sg_id);
        self.vm.release_finalized();
        true
    }

    pub(crate) fn run_jobs(&mut self) -> Result<(), JsError> {
        self.vm.release_finalized();
        let res = self.jobs.drain(&self.vm, &self.deadline, true).map_err(JsError::ExecutionError);
        self.notify_rejections();
        self.sync_work_counters();
        res
    }

    fn finish_turn<T>(&self, value: Result<T, JsError>) -> Result<T, JsError> {
        let drained = self.jobs.drain(&self.vm, &self.deadline, false);
        self.notify_rejections();
        self.sync_work_counters();
        let value = value?;
        drained.map_err(JsError::ExecutionError)?;
        Ok(value)
    }

    fn sync_work_counters(&self) {
        counters::sync_vm(&self.vm, &self.prev_units, &self.prev_ops, &self.prev_gc);
    }

    pub(crate) fn embedder_parses(&self) -> u64 {
        self.embedder_parses
    }

    pub(crate) fn total_parses(&self) -> u64 {
        self.total_parses.get()
    }

    pub(crate) fn kept_parses(&self) -> usize {
        self.shared_scripts.len()
    }

    fn compile_cached(&mut self, source: &str, shared: bool) -> Result<Rc<sg_bytecode::Function>, CompileError> {
        if shared {
            if let Some(f) = self.shared_scripts.get(source) {
                return Ok(Rc::clone(f));
            }
        }
        self.total_parses.set(self.total_parses.get().wrapping_add(1));
        let func = compile_script(source, COMPILE_STACK)?;
        if shared {
            self.embedder_parses += 1;
            self.shared_scripts.insert(source.into(), Rc::clone(&func));
        }
        Ok(func)
    }

    fn notify_rejections(&self) {
        notify_rejections(
            &self.vm,
            &self.diag,
            &self.realms,
            self.current_realm.0,
            &self.jobs,
            &self.deadline,
        );
    }

    pub(crate) fn set_error_reports(&mut self, on: bool, keep_text: bool) {
        self.diag.set_error_reports(&self.vm, on, keep_text);
    }

    pub(crate) fn set_rejection_events(&mut self, on: bool) {
        self.diag.set_rejection_events(&self.vm, on);
    }

    pub(crate) fn set_error_events(&mut self, on: bool) {
        self.diag.set_error_events(on);
    }

    pub(crate) fn register_script(&mut self, name: &str, url: &str, muted: bool) {
        self.diag.register_script(self.current_realm.0, name, url, muted);
    }

    pub(crate) fn set_document_url(&mut self, url: &str) {
        self.diag.set_document_url(self.current_realm.0, url);
    }

    pub(crate) fn take_error_reports(&mut self) -> Vec<ErrorReport> {
        if !self.diag.error_reports_on.get() {
            return Vec::new();
        }
        events::drain_unannounced_rejection_reports(&self.vm, &self.diag, self.current_realm.0);
        self.diag.take_reports()
    }

    pub(crate) fn take_reported_errors(&mut self) -> Vec<String> {
        self.diag.take_reported_texts()
    }

    pub(crate) fn take_unsupported(&mut self) -> Vec<(String, String, u64, Option<ScriptPosition>)> {
        self.diag.take_unsupported()
    }

    pub(crate) fn set_console_handler(&mut self, handler: Arc<ConsoleHandler>) {
        if let Some(state) = self.vm.host_state::<SgHostState>() {
            state.console_state.set_handler(handler);
        }
    }

    pub(crate) fn set_console_shape_handler(&mut self, handler: Arc<ConsoleHandler>) {
        if let Some(state) = self.vm.host_state::<SgHostState>() {
            state.console_state.set_shape_handler(handler);
        }
    }

    pub(crate) fn set_console_live(&mut self, live: Option<Arc<ConsoleLive>>) {
        if let Some(state) = self.vm.host_state::<SgHostState>() {
            state.console_state.set_live(live);
        }
    }

    pub(crate) fn set_console_redaction(&mut self, on: bool) {
        if let Some(state) = self.vm.host_state::<SgHostState>() {
            state.console_state.set_redaction(on);
        }
    }

    pub(crate) fn set_console_held_counter(&mut self, counter: Option<Arc<std::sync::atomic::AtomicUsize>>) {
        if let Some(state) = self.vm.host_state::<SgHostState>() {
            state.console_state.set_held_counter(counter);
        }
    }

    pub(crate) fn flush_console(&mut self) {
        if let Some(state) = self.vm.host_state::<SgHostState>() {
            state.console_state.flush();
        }
    }

    pub(crate) fn set_loop_iteration_limit(&mut self, limit: u64) {
        self.vm.set_loop_iteration_limit(limit);
    }

    pub(crate) fn clear_interrupt(&mut self) {
        self.vm.clear_interrupt();
    }

    pub(crate) fn set_interrupt(&mut self, word: Arc<AtomicU64>, turn: u64) {
        self.vm.set_interrupt(word, turn);
    }

    pub(crate) fn end_turn(&mut self) {
        let _ = self.vm.end_of_turn();
        self.vm.release_finalized();
    }

    pub(crate) fn collect(&mut self) {
        self.vm.collect();
        self.vm.release_finalized();
    }

    pub(crate) fn host_script_compiles(&self) -> u64 {
        self.host_compiles
    }

    pub(crate) fn enable_webassembly(&mut self) -> Result<(), JsError> {
        self.realm_gone()?;
        let realm_idx = self.current_realm.0;
        let realm = rustkit_wasm::SgWasmRealm::new();
        self.in_current_realm(|vm| {
            let cx = vm.scope();
            let natives = rustkit_wasm::sg_natives(&cx, &realm)
                .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
            let global = cx.at(intrinsic::GLOBAL);
            let key = cx.key("__rustkit_wasm_natives")
                .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
            cx.define(global, key, natives, Attrs::DATA)
                .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
            Ok(())
        })?;
        let installed = self.evaluate_script(
            &format!(
                "(function () {{ var n = globalThis.__rustkit_wasm_natives; delete globalThis.__rustkit_wasm_natives; ({})(n); }})()",
                rustkit_wasm::PRELUDE
            ),
            None,
            false,
            true,
            true,
        );
        let _ = self.in_current_realm(|vm| {
            let cx = vm.scope();
            let global = cx.at(intrinsic::GLOBAL);
            if let Ok(key) = cx.key("__rustkit_wasm_natives") {
                let _ = cx.delete(global, key);
            }
            Ok(())
        });
        installed?;
        if let Some(old) = self.wasm.insert(realm_idx, realm) {
            old.release(&self.vm);
        }
        Ok(())
    }

    pub(crate) fn evaluate_script(
        &mut self,
        source: &str,
        path: Option<&str>,
        documents: bool,
        drain_jobs: bool,
        install: bool,
    ) -> Result<JsValue, JsError> {
        self.sync_locale();
        self.vm.release_finalized();
        let realm_idx = self.current_realm.0;
        let announce = path.is_some();
        let origin = match path {
            Some(p) => ScriptOrigin {
                name: Rc::from(p),
                withheld: Some(self.diag.compiles_withheld(p, realm_idx)),
            },
            None if documents => ScriptOrigin { name: Rc::from(""), withheld: Some(false) },
            None => ScriptOrigin::default(),
        };
        let strict_src;
        let compile_src = if self.strict_mode && !install {
            strict_src = format!("\"use strict\";\n{source}");
            strict_src.as_str()
        } else {
            source
        };
        let main = match self.compile_cached(compile_src, install) {
            Ok(f) => f,
            Err(CompileError::Syntax(msg)) => {
                if (announce || self.diag.error_reports_on.get()) && !self.deadline.hit.get() {
                    if let (Ok(sg_realm), Ok(host_handle)) = (self.current_sg_realm(), self.current_host_handle()) {
                        let site = ThrowSite { origin: origin.clone(), line: 0, column: 0 };
                        let withheld = origin.withheld.unwrap_or(true);
                        self.vm.with_realm(sg_realm, || {
                            let cx = self.vm.scope();
                            let _ = cx.error(ErrorKind::Syntax, &msg);
                            if let Ok(err_val) = cx.caught() {
                                if let Ok(host) = cx.pinned(host_handle) {
                                    let report = build_report(&cx, err_val, Some(&site), &[], &self.diag, false, false);
                                    let canceled = if announce {
                                        self.diag.announce_error(
                                            &cx,
                                            host,
                                            err_val,
                                            realm_idx,
                                            Some(&site),
                                            withheld,
                                            &self.deadline,
                                        )
                                    } else {
                                        false
                                    };
                                    if self.diag.error_reports_on.get() {
                                        self.diag.push_report(ErrorReport { canceled, ..report });
                                    }
                                }
                            }
                        });
                        if drain_jobs {
                            let _ = self.jobs.drain(&self.vm, &self.deadline, false);
                            self.notify_rejections();
                        }
                    }
                }
                return Err(JsError::ParseError(msg));
            }
            Err(err) => return Err(map_compile_err(err)),
        };
        let prog = self
            .vm
            .load_with_origin(&main, origin.clone())
            .map_err(|_| JsError::ExecutionError("Script verification failed".into()))?;
        let realm = self.current_sg_realm()?;
        let host_handle = self.current_host_handle()?;
        self.vm.clear_throw_site();
        let val = self.vm.with_realm(realm, || {
            let cx = self.vm.scope();
            match cx.run(prog) {
                Ok(v) => Ok(from_sg_value(&cx, v)),
                Err(Halt::Throw) => {
                    let throw_frames = self.vm.take_throw_frames();
                    let site = self.vm.take_throw_site().unwrap_or_else(|| ThrowSite {
                        origin: origin.clone(),
                        line: 0,
                        column: 0,
                    });
                    if let Ok(err_val) = cx.caught() {
                        let text = describe_value(&cx, err_val);
                        if announce || self.diag.error_reports_on.get() {
                            let withheld = site.origin.withheld.or(origin.withheld);
                            let report = build_report(&cx, err_val, Some(&site), &throw_frames, &self.diag, false, false);
                            let canceled = if announce {
                                match withheld {
                                    Some(w) => match cx.pinned(host_handle) {
                                        Ok(host) => self.diag.announce_error(
                                            &cx,
                                            host,
                                            err_val,
                                            realm_idx,
                                            Some(&site),
                                            w,
                                            &self.deadline,
                                        ),
                                        Err(_) => false,
                                    },
                                    None => false,
                                }
                            } else {
                                false
                            };
                            if self.diag.error_reports_on.get() {
                                self.diag.push_report(ErrorReport { canceled, ..report });
                            }
                        }
                        Err(format_error_with_frames(&text, &throw_frames))
                    } else {
                        Err("Uncaught exception".to_owned())
                    }
                }
                Err(h) => Err(format_halt(&self.vm, h)),
            }
        });
        let val = val.map_err(JsError::ExecutionError);
        if drain_jobs {
            self.finish_turn(val)
        } else {
            self.sync_work_counters();
            val
        }
    }

    fn host_function(&mut self, wrapped: String, install: bool) -> Result<Persistent, JsError> {
        if install {
            let main = self.compile_cached(&wrapped, true).map_err(map_compile_err)?;
            let prog = self
                .vm
                .load(&main)
                .map_err(|_| JsError::ExecutionError("Host script verification failed".into()))?;
            return self.in_current_realm(|vm| {
                let cx = vm.scope();
                let val = cx
                    .run(prog)
                    .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
                if !cx.is_callable(val) {
                    return Err(JsError::ExecutionError("host script is not a function".into()));
                }
                Ok(cx.pin(val))
            });
        }
        self.host_fn_uses += 1;
        let uses = self.host_fn_uses;
        let realm_idx = self.current_realm.0;
        if let Some((handle, used)) = self
            .host_fns
            .get_mut(&realm_idx)
            .and_then(|fns| fns.get_mut(wrapped.as_str()))
        {
            *used = uses;
            return Ok(*handle);
        }
        self.host_compiles += 1;
        let main = self.compile_cached(&wrapped, false).map_err(map_compile_err)?;
        let prog = self
            .vm
            .load(&main)
            .map_err(|_| JsError::ExecutionError("Host script verification failed".into()))?;
        let handle = self.in_current_realm(|vm| {
            let cx = vm.scope();
            let val = cx
                .run(prog)
                .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
            if !cx.is_callable(val) {
                return Err(JsError::ExecutionError("host script is not a function".into()));
            }
            Ok(cx.pin(val))
        })?;
        let fns = self.host_fns.entry(realm_idx).or_default();
        if fns.len() >= HOST_FN_CAP {
            if let Some(oldest) = fns.iter().min_by_key(|(_, (_, u))| *u).map(|(k, _)| k.clone()) {
                if let Some((old_h, _)) = fns.remove(&oldest) {
                    self.vm.unpin(old_h);
                }
            }
        }
        fns.insert(wrapped.into_boxed_str(), (handle, uses));
        Ok(handle)
    }

    pub(crate) fn call_with_host(
        &mut self,
        source: &str,
        args: &[&str],
        drain_jobs: bool,
        install: bool,
    ) -> Result<JsValue, JsError> {
        self.vm.release_finalized();
        let wrapped = format!("(function (__rk, __a, __realm) {{\n{source}\n}})");
        let func_handle = self.host_function(wrapped, install)?;
        let host_handle = self.current_host_handle()?;
        let realm_num = self.current_realm.0 as f64;
        let val = self.in_current_realm(|vm| {
            let cx = vm.scope();
            let func = cx
                .pinned(func_handle)
                .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
            let host = cx
                .pinned(host_handle)
                .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
            let mut str_args = Vec::with_capacity(args.len());
            for a in args {
                str_args.push(
                    cx.string(a)
                        .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?,
                );
            }
            let arr = cx
                .array_of(&str_args)
                .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
            let r = cx.number(realm_num);
            let out = cx
                .call(func, cx.undefined(), &[host, arr, r])
                .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
            Ok(from_sg_value(&cx, out))
        });
        if install {
            self.vm.unpin(func_handle);
        }
        if drain_jobs {
            self.finish_turn(val)
        } else {
            self.sync_work_counters();
            val
        }
    }

    pub(crate) fn reserve_slots(&mut self, shared: bool, names: &[&str]) -> Result<(), JsError> {
        let target = if shared {
            self.shared
        } else {
            self.current_host_handle()?
        };
        self.in_current_realm(|vm| {
            let cx = vm.scope();
            let obj = cx
                .pinned(target)
                .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
            for name in names {
                let s = cx.child();
                let key = s
                    .key(name)
                    .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
                let exists = s
                    .has_own(obj, key)
                    .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
                if !exists {
                    s.define(obj, key, s.undefined(), Attrs::DATA)
                        .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
                }
            }
            Ok(())
        })
    }

    pub(crate) fn define_private_symbols(&mut self, names: &[&str]) -> Result<(), JsError> {
        let target = self.current_host_handle()?;
        self.in_current_realm(|vm| {
            let cx = vm.scope();
            let obj = cx
                .pinned(target)
                .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
            for name in names {
                let s = cx.child();
                let desc = s
                    .string(name)
                    .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
                let sym = s
                    .private_symbol(desc)
                    .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
                let key = s
                    .key(name)
                    .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
                s.define(obj, key, sym, Attrs::DATA)
                    .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
            }
            Ok(())
        })
    }

    pub(crate) fn keep_function(&mut self, source: &str) -> Result<KeptFunction, JsError> {
        let main = compile_script(source, COMPILE_STACK).map_err(map_compile_err)?;
        let prog = self
            .vm
            .load(&main)
            .map_err(|_| JsError::ExecutionError("Script verification failed".into()))?;
        let handle = self.in_current_realm(|vm| {
            let cx = vm.scope();
            let val = cx
                .run(prog)
                .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
            if !cx.is_callable(val) {
                return Err(JsError::ExecutionError(format!("{source} is not a function")));
            }
            Ok(cx.pin(val))
        })?;
        self.kept.push(handle);
        Ok(KeptFunction {
            runtime: self.kept_owner,
            index: self.kept.len() - 1,
        })
    }

    pub(crate) fn call_kept(&mut self, function: KeptFunction, args: &[JsValue]) -> Result<JsValue, JsError> {
        if function.runtime != self.kept_owner {
            return Err(JsError::ExecutionError("a kept function from another runtime".into()));
        }
        let Some(&handle) = self.kept.get(function.index) else {
            return Err(JsError::ExecutionError("no such kept function".into()));
        };
        let res = self.in_current_realm(|vm| {
            let cx = vm.scope();
            let callee = cx
                .pinned(handle)
                .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
            let mut sg_args = Vec::with_capacity(args.len());
            for a in args {
                sg_args.push(
                    to_sg_value(&cx, a.clone())
                        .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?,
                );
            }
            let out = cx
                .call(callee, cx.undefined(), &sg_args)
                .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
            Ok(from_sg_value(&cx, out))
        });
        self.finish_turn(res)
    }

    fn define_global_native(
        &mut self,
        name: &str,
        length: usize,
        func: sg_vm::NativeFn<HeapStore>,
    ) -> Result<(), JsError> {
        self.in_current_realm(|vm| {
            let cx = vm.scope();
            let global = cx.at(intrinsic::GLOBAL);
            let f = cx
                .function(name, length as u32, func)
                .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
            let key = cx
                .key(name)
                .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))?;
            cx.define(global, key, f, Attrs::HIDDEN)
                .map_err(|h| JsError::ExecutionError(format_halt(vm, h)))
        })
    }

    pub(crate) fn register_plain(
        &mut self,
        name: &str,
        length: usize,
        func: HostFunctionWithCaller,
    ) -> Result<(), JsError> {
        let sg_realm = self.current_sg_realm()?;
        if let Some(state) = self.vm.host_state::<SgHostState>() {
            state
                .callbacks
                .borrow_mut()
                .insert((sg_realm, name.to_owned()), Rc::new(Callback::Plain { func }));
        }
        self.define_global_native(name, length, dispatch_registered)
    }

    pub(crate) fn register_stack(
        &mut self,
        name: &str,
        length: usize,
        func: HostFunctionWithStack,
    ) -> Result<(), JsError> {
        let sg_realm = self.current_sg_realm()?;
        if let Some(state) = self.vm.host_state::<SgHostState>() {
            state
                .callbacks
                .borrow_mut()
                .insert((sg_realm, name.to_owned()), Rc::new(Callback::Stack { func }));
        }
        self.define_global_native(name, length, dispatch_registered)
    }

    pub(crate) fn register_handle(
        &mut self,
        name: &str,
        length: usize,
        func: HandleFunction,
    ) -> Result<(), JsError> {
        let sg_realm = self.current_sg_realm()?;
        if let Some(state) = self.vm.host_state::<SgHostState>() {
            state
                .callbacks
                .borrow_mut()
                .insert((sg_realm, name.to_owned()), Rc::new(Callback::Handle { func }));
        }
        self.define_global_native(name, length, dispatch_registered)
    }

    pub(crate) fn register_group(
        &mut self,
        name: &str,
        length: usize,
        func: GroupFunction,
    ) -> Result<(), JsError> {
        let sg_realm = self.current_sg_realm()?;
        if let Some(state) = self.vm.host_state::<SgHostState>() {
            state
                .callbacks
                .borrow_mut()
                .insert((sg_realm, name.to_owned()), Rc::new(Callback::Group { func }));
        }
        self.define_global_native(name, length, dispatch_registered)
    }

    pub(crate) fn register_html_dda(&mut self, name: &str) -> Result<(), JsError> {
        self.define_global_native(name, 0, html_dda_native)
    }

    pub(crate) fn register_script_runner(&mut self, name: &str) -> Result<(), JsError> {
        self.define_global_native(name, 1, script_runner_native)
    }

    pub(crate) fn register_module_script(&mut self, name: &str) -> Result<(), JsError> {
        self.define_global_native(name, 2, module::sg_module_script)
    }

    pub(crate) fn current_module_realm(&self) -> usize {
        self.current_sg_realm()
            .map(|r| r.index() as usize)
            .unwrap_or(self.current_realm.0)
    }

    pub(crate) fn begin_module_served(&mut self, url: &str, served: &str, source: &str) -> Result<ModuleHandle, String> {
        let sg_realm = self.current_sg_realm().map_err(|e| e.to_string())?;
        let realm_idx = sg_realm.index() as usize;
        let vm = &self.vm;
        let modules = self.modules.clone();
        vm.with_realm(sg_realm, || modules.borrow_mut().begin_module_served(vm, realm_idx, url, served, source))
    }

    pub(crate) fn supply_module(&mut self, wanted: &WantedModule, outcome: Result<FetchedModule, String>) {
        let mut realms = self.modules.borrow_mut().take_waiting_realms(wanted);
        if realms.is_empty() {
            if let Ok(sg_realm) = self.current_sg_realm() {
                realms.push(sg_realm.index() as usize);
            }
        }
        let vm = &self.vm;
        let modules = self.modules.clone();
        for realm_idx in realms {
            if let Some(sg_realm) = self.realms.iter().flatten().find(|r| r.index() as usize == realm_idx).copied() {
                vm.with_realm(sg_realm, || {
                    module::supply_and_settle(&modules, vm, realm_idx, &wanted.url, outcome.clone());
                });
            }
        }
        let _ = self.jobs.drain(&self.vm, &self.deadline, false);
        self.notify_rejections();
        self.sync_work_counters();
    }

    pub(crate) fn poll_module(&mut self, handle: &ModuleHandle) -> ModuleState {
        let Some(sg_realm) = self.realms.iter().flatten().find(|r| r.index() as usize == handle.1).copied() else {
            return ModuleState::Failed("the realm was dropped".into());
        };
        let vm = &self.vm;
        let modules = self.modules.clone();
        vm.with_realm(sg_realm, || module::poll_module_entry(&modules, vm, handle, &self.jobs, &self.deadline))
    }

    pub(crate) fn stash_base64(&mut self, key: u64, base64: &str) -> bool {
        let cleaned: String = base64.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        match B64_LOOSE.decode(cleaned.as_bytes()) {
            Ok(bytes) => {
                self.byte_stash.borrow_mut().insert(key, bytes);
                true
            }
            Err(_) => false,
        }
    }
}
