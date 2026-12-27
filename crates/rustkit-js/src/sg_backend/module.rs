//! ES module host for the Striped Gorilla (`sg`) backend, implementing the HTML module loading, import-map,
//! integrity, and evaluation surface on `sg_bytecode::compile_module` and `sg_vm::Vm::{add_module, link, evaluate}`.

use super::convert::format_halt;
use super::COMPILE_STACK;
use crate::import_map::ImportMap;
use crate::module_rules::{
    of_realm, DynamicImportFailure, FetchedModule, ModuleHandle, ModuleState, RealmModuleRules, WantedModule,
};
use crate::{JsError, JsRuntime};
use sg_bytecode::compile_module;
use sg_store::HeapStore;
use sg_vm::{ModuleId, Vm};
use std::collections::{HashMap, HashSet};
use url::Url;

#[derive(Default)]
pub(crate) struct SgModuleHost {
    pub(crate) rules: RealmModuleRules<usize>,
    /// Loaded modules by `(realm_idx, canonical_url)`.
    modules: HashMap<(usize, String), LoadedModule>,
    /// Root handles started by `begin_module_served`, keyed by `(realm_idx, url)`.
    roots: HashMap<(usize, String), RootEntry>,
    /// Modules currently waiting on missing dependencies.
    pending: Vec<(usize, String)>,
}

struct LoadedModule {
    id: ModuleId,
    /// Served URL (post-redirect) used as referrer for its own imports.
    served: String,
    /// Unresolved `(request_index, resolved_url)` pairs still waiting for `supply_module`.
    missing: Vec<(usize, String)>,
}

enum RootEntry {
    Loading(ModuleId),
    Done,
    Failed(String),
    Threw(String),
}

impl SgModuleHost {
    pub(crate) fn drop_realm(&mut self, realm: usize) {
        self.rules.forget_realm(&realm);
        self.modules.retain(|(r, _), _| *r != realm);
        self.roots.retain(|(r, _), _| *r != realm);
        self.pending.retain(|(r, _)| *r != realm);
    }

    pub(crate) fn set_base(&mut self, url: &str) {
        *self.rules.base.borrow_mut() = Url::parse(url).ok();
    }

    pub(crate) fn add_import_map(&mut self, realm: usize, text: &str) -> Result<Vec<String>, String> {
        let base = self
            .rules
            .base
            .borrow()
            .clone()
            .ok_or_else(|| "cannot parse an import map without a document base URL".to_owned())?;
        let (parsed, warnings) = ImportMap::parse(text, &base)?;
        let mut maps = self.rules.import_maps.borrow_mut();
        if let Some((_, existing)) = maps.iter_mut().find(|(r, _)| *r == realm) {
            existing.merge(parsed);
        } else {
            maps.push((realm, parsed));
        }
        Ok(warnings)
    }

    fn resolve(&self, realm: usize, referrer: &str, specifier: &str) -> Result<String, String> {
        let base = Url::parse(referrer)
            .ok()
            .or_else(|| self.rules.base.borrow().clone());
        let maps = self.rules.import_maps.borrow();
        let map = of_realm(&maps, &realm);
        if let Some(map) = map {
            if let Some(base) = &base {
                match map.resolve(specifier, base) {
                    Ok(Some(url)) => return Ok(url.into()),
                    Ok(None) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        if let Ok(abs) = Url::parse(specifier) {
            return Ok(abs.into());
        }
        if specifier.starts_with('/') || specifier.starts_with("./") || specifier.starts_with("../") {
            if let Some(base) = &base {
                return base
                    .join(specifier)
                    .map(String::from)
                    .map_err(|e| format!("invalid module specifier `{specifier}`: {e}"));
            }
        }
        Err(format!("bare module specifier `{specifier}` could not be resolved"))
    }

    fn integrity_for(&self, realm: usize, url: &str) -> Option<String> {
        let elems = self.rules.elements.borrow();
        if let Some(list) = elems.get(url) {
            if let Some(val) = of_realm(list, &realm) {
                return val.clone();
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
    ) -> Result<ModuleId, String> {
        if let Some(existing) = self.modules.get(&(realm, url.to_owned())) {
            return Ok(existing.id);
        }
        let code = compile_module(source, COMPILE_STACK).map_err(|e| format!("{e:?}"))?;
        let id = vm
            .add_module(code, served)
            .map_err(|e| format!("module verification failed: {e:?}"))?;
        let requests = vm.module_requests(id);
        let mut missing = Vec::new();
        for (idx, req) in requests.into_iter().enumerate() {
            let spec = String::from_utf16_lossy(&req);
            let resolved = self.resolve(realm, served, &spec)?;
            if let Some(dep) = self.modules.get(&(realm, resolved.clone())) {
                vm.set_module(id, idx, dep.id);
            } else {
                missing.push((idx, resolved.clone()));
                self.request_if_new(realm, &resolved);
            }
        }
        let has_missing = !missing.is_empty();
        self.modules.insert(
            (realm, url.to_owned()),
            LoadedModule { id, served: served.to_owned(), missing },
        );
        if has_missing {
            self.pending.push((realm, url.to_owned()));
        }
        Ok(id)
    }

    fn request_if_new(&self, realm: usize, url: &str) {
        let mut asked = self.rules.asked.borrow_mut();
        let entry = asked.entry(url.to_owned()).or_default();
        if !entry.contains(&realm) {
            entry.push(realm);
            let integrity = self.integrity_for(realm, url);
            self.rules
                .requested
                .borrow_mut()
                .push(WantedModule { url: url.to_owned(), integrity });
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
        let id = self.load_source(vm, realm, url, served, source)?;
        self.roots.insert((realm, url.to_owned()), RootEntry::Loading(id));
        Ok(ModuleHandle(url.to_owned(), realm))
    }

    pub(crate) fn supply_module(
        &mut self,
        vm: &Vm<HeapStore>,
        realm: usize,
        url: &str,
        outcome: Result<FetchedModule, String>,
    ) {
        match outcome {
            Ok(fetched) => match self.load_source(vm, realm, url, &fetched.final_url, &fetched.source) {
                Ok(id) => self.wire_newly_loaded(vm, realm, url, id),
                Err(err) => {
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

    pub(crate) fn poll_module(&mut self, vm: &Vm<HeapStore>, handle: &ModuleHandle) -> ModuleState {
        let key = (handle.1, handle.0.clone());
        let id = match self.roots.get(&key) {
            Some(RootEntry::Done) => return ModuleState::Done,
            Some(RootEntry::Failed(e)) => return ModuleState::Failed(e.clone()),
            Some(RootEntry::Threw(e)) => return ModuleState::Threw(e.clone()),
            Some(RootEntry::Loading(id)) => *id,
            None => return ModuleState::Failed("unknown module handle".into()),
        };
        let mut seen = HashSet::new();
        match self.graph_ready(handle.1, &handle.0, &mut seen) {
            Ok(false) => return ModuleState::Loading,
            Err(e) => {
                self.roots.insert(key, RootEntry::Failed(e.clone()));
                return ModuleState::Failed(e);
            }
            Ok(true) => {}
        }
        if let Err(halt) = vm.link(id) {
            let msg = format_halt(vm, halt);
            self.roots.insert(key, RootEntry::Failed(msg.clone()));
            return ModuleState::Failed(msg);
        }
        match vm.evaluate(id) {
            Ok(()) => {
                let _ = vm.run_jobs();
                let _ = vm.end_of_turn();
                vm.release_finalized();
                self.roots.insert(key, RootEntry::Done);
                ModuleState::Done
            }
            Err(halt) => {
                let msg = format_halt(vm, halt);
                self.roots.insert(key, RootEntry::Threw(msg.clone()));
                ModuleState::Threw(msg)
            }
        }
    }
}

impl JsRuntime {
    pub fn set_module_base(&mut self, url: &str) {
        self.sg.modules.set_base(url);
    }

    pub fn add_import_map(&mut self, text: &str) -> Result<Vec<String>, String> {
        self.sg.modules.add_import_map(self.current_realm.0, text)
    }

    pub fn begin_module(&mut self, url: &str, source: &str) -> Result<ModuleHandle, String> {
        self.begin_module_served(url, url, source)
    }

    pub fn begin_module_served(&mut self, url: &str, served: &str, source: &str) -> Result<ModuleHandle, String> {
        self.sg.begin_module_served(url, served, source)
    }

    pub fn take_dynamic_import_failures(&mut self) -> Vec<DynamicImportFailure> {
        Vec::new()
    }

    pub fn name_module(&mut self, url: &str, integrity: Option<&str>) {
        self.sg
            .modules
            .rules
            .elements
            .borrow_mut()
            .entry(url.to_owned())
            .or_default()
            .push((self.current_realm.0, integrity.map(str::to_owned)));
    }

    pub fn module_integrity(&self, url: &str) -> Option<String> {
        self.sg.modules.integrity_for(self.current_realm.0, url)
    }

    pub fn register_module_script_function(&mut self, name: &str) -> Result<(), JsError> {
        self.sg.register_html_dda(name)
    }

    pub fn take_module_requests(&mut self) -> Vec<WantedModule> {
        self.sg.modules.rules.requested.borrow_mut().drain(..).collect()
    }

    pub fn supply_module(&mut self, requested: impl Into<WantedModule>, outcome: Result<FetchedModule, String>) {
        let wanted = requested.into();
        self.sg.supply_module(&wanted.url, outcome);
    }

    pub fn poll_module(&mut self, handle: &ModuleHandle) -> ModuleState {
        self.sg.poll_module(handle)
    }
}
