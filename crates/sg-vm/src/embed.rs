//! Embedder-facing VM helpers: persistent GC-rooted handles, arbitrary host state for natives, re-entrant script
//! execution from inside a [`Scope`], and multiple realms in one heap.

use crate::interp::{Halt, ModuleId, Vm};
use crate::scope::{Local, Scope};
use crate::store::Store;
use std::any::Any;

/// Host handler for dynamic `import(specifier)`, returning a Promise for the module namespace.
pub type DynamicImport<S> = for<'s> fn(&'s Scope<'_, S>, Local<'s>) -> Result<Local<'s>, Halt>;

/// Host handler for dynamic `import(specifier, options?)`, returning a Promise for the module namespace.
pub type DynamicImportWith<S> = for<'s> fn(&'s Scope<'_, S>, Local<'s>, Option<Local<'s>>) -> Result<Local<'s>, Halt>;

/// A GC-rooted handle that outlives a [`Scope`] (for kept JS callbacks and host-held references).
///
/// Released explicitly with [`Vm::unpin`] or [`Scope::unpin`]. Using a handle after it has been unpinned panics.
/// It belongs to the VM that pinned the value: another one has another value at its place. A debug build panics then.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Persistent {
    place: u32,
    #[cfg(debug_assertions)]
    owner: u64,
}

/// A number for each VM of the process, for [`Persistent`].
#[cfg(debug_assertions)]
pub(crate) fn next_owner() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Identifies a JavaScript realm inside a [`Vm`] (all realms share one heap, symbol registry, and microtask queue).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RealmId(pub(crate) u32);

impl RealmId {
    /// The initial realm created by [`Vm::new`].
    pub const MAIN: RealmId = RealmId(0);

    /// Numeric identifier for storing a realm handle in a JS slot.
    pub const fn raw(self) -> u32 {
        self.0
    }

    /// Reconstructs a [`RealmId`] from its numeric slot value.
    pub const fn from_raw(id: u32) -> Self {
        RealmId(id)
    }

    pub fn index(self) -> u32 {
        self.0
    }
}

/// Restores `saved` as the store's active realm on drop, guaranteeing realm balance across returns and throws.
pub(crate) struct RealmGuard<'a, S: Store> {
    store: &'a S,
    saved: u32,
}

impl<'a, S: Store> RealmGuard<'a, S> {
    #[inline]
    pub(crate) fn enter(store: &'a S, target: u32) -> Self {
        let saved = store.active_realm();
        if saved != target {
            store.switch_realm(target);
        }
        RealmGuard { store, saved }
    }
}

impl<S: Store> Drop for RealmGuard<'_, S> {
    #[inline]
    fn drop(&mut self) {
        if self.store.active_realm() != self.saved {
            self.store.switch_realm(self.saved);
        }
    }
}

impl<S: Store> Vm<S> {
    /// Where the value of `handle` is pinned.
    #[inline]
    fn place_of(&self, handle: Persistent) -> u32 {
        #[cfg(debug_assertions)]
        assert_eq!(handle.owner, self.owner, "a pinned value of another VM");
        handle.place
    }

    /// Attaches arbitrary Rust state reachable from native callbacks via [`Scope::host_state`].
    pub fn set_host_state<T: 'static>(&mut self, state: T) {
        self.around.state = Some(Box::new(state));
    }

    /// Borrows the Rust state previously attached with [`Vm::set_host_state`].
    pub fn host_state<T: 'static>(&self) -> Option<&T> {
        self.around.state.as_deref().and_then(<dyn Any>::downcast_ref::<T>)
    }

    /// Allows enumerating own property names of the global object (disabled by default for bare-VM parity tests).
    pub fn set_allow_global_names(&self, allow: bool) {
        self.around.allow_global_names.set(allow);
    }

    /// Whether enumerating own property names of the global object is enabled.
    pub fn allow_global_names(&self) -> bool {
        self.around.allow_global_names.get()
    }

    /// Populates `error.message` with SG's diagnostic wording for VM errors whose exact Chrome wording is not yet
    /// pinned (disabled by default for bare-VM Chrome-pinning tests so `e.message` stops instead of diverging).
    pub fn set_allow_unworded_messages(&self, allow: bool) {
        self.around.allow_unworded_messages.set(allow);
    }

    /// Whether unworded VM errors expose their diagnostic `message` string instead of a `NOT_BUILT` accessor.
    pub fn allow_unworded_messages(&self) -> bool {
        self.around.allow_unworded_messages.get()
    }

    /// Installs the host handler for dynamic `import(specifier)`.
    pub fn set_dynamic_import(&self, handler: DynamicImport<S>) {
        self.dynamic_import.set(Some(handler));
    }

    /// Installs the host handler for dynamic `import(specifier, options?)` (including import attributes).
    pub fn set_dynamic_import_with(&self, handler: DynamicImportWith<S>) {
        self.dynamic_import_with.set(Some(handler));
    }

    /// Installs what is asked when a module's code is interrupted: whether the host did it, and not the engine's own
    /// limit. [`Vm::module_stopped_by_host`] gives the answer again.
    pub fn set_module_stop(&self, by_host: fn(&Vm<S>) -> bool) {
        self.module_stop.set(Some(by_host));
    }

    /// Releases a [`Persistent`] handle so the collector no longer roots its value.
    pub fn unpin(&self, handle: Persistent) {
        self.store.unpin(self.place_of(handle));
    }

    /// The initial realm created by [`Vm::new`].
    pub fn main_realm(&self) -> RealmId {
        RealmId::MAIN
    }

    /// The realm currently entered on this VM.
    pub fn active_realm(&self) -> RealmId {
        RealmId(self.store.active_realm())
    }

    /// Creates a new realm in the same heap with its own global object and intrinsic prototypes.
    /// Call `vm.with_realm(id, || sg_builtins::install(&vm))` to populate the standard library in it.
    pub fn new_realm(&self) -> Result<RealmId, Halt> {
        let id = self.store.new_realm().ok_or(Halt::Unsupported("another realm after 65536"))?;
        let result = {
            let _guard = RealmGuard::enter(&self.store, id);
            self.init_realm(id, false)
        };
        match result {
            Ok(()) => Ok(RealmId(id)),
            Err(err) => {
                self.store.drop_realm(id);
                Err(err)
            }
        }
    }

    /// Runs `f` with `realm` active, restoring the previous realm on return or unwind. All that `f` does shares one
    /// budget of native stack, that of the script that is running if there is one.
    pub fn with_realm<R>(&self, realm: RealmId, f: impl FnOnce() -> R) -> R {
        let _guard = RealmGuard::enter(&self.store, realm.0);
        let _stack_guard = self.enter_stack();
        f()
    }

    /// Runs loaded program `main` in `realm` (the same loaded program may be run in any realm).
    pub fn run_in_realm(&self, realm: RealmId, main: u32) -> Result<S::V, Halt> {
        self.with_realm(realm, || self.run(main))
    }

    /// Drops `realm`, releasing its intrinsics and global table so GC can collect closed frames.
    /// Panics if `realm` is [`RealmId::MAIN`] or currently active.
    pub fn drop_realm(&self, realm: RealmId) {
        self.templates.borrow_mut().retain(|&(r, _, _), _| r != realm.0);
        self.store.drop_realm(realm.0);
    }

    /// Forces a full garbage collection.
    pub fn collect(&self) {
        self.store.collect();
    }

    /// How many collected host payloads await safe-point release.
    pub fn pending_finalizers(&self) -> usize {
        self.store.pending_finalizers()
    }

    /// Drops all collected host payloads at a safe point and returns how many were released.
    pub fn release_finalized(&self) -> usize {
        self.store.release_finalized()
    }

    /// Total external buffer bytes currently accounted outside the JS heap spaces.
    pub fn external_bytes(&self) -> usize {
        self.store.external_bytes()
    }

    /// End-of-turn checkpoint: clears `WeakRef` `KeepDuringJob` roots, runs `FinalizationRegistry` cleanup callbacks
    /// for targets collected while their registry remained live, and releases finalized host payloads.
    pub fn end_of_turn(&self) -> Result<(), Halt> {
        self.store.clear_kept_objects();
        self.store.drain_cleared_finalizers();
        let mut first_err: Option<Halt> = None;
        while let Some((registry, held)) = self.store.pop_pending_cleanup() {
            let cx = self.scope();
            let reg = cx.root(registry)?;
            let held = cx.root(held)?;
            let cleanup = cx.slot(reg, 0)?;
            if cx.is_callable(cleanup) {
                if let Err(err) = cx.call(cleanup, cx.undefined(), &[held]) {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                    if matches!(err, Halt::Throw) {
                        self.store.take_pending();
                    } else {
                        self.release_finalized();
                        return Err(err);
                    }
                }
            }
        }
        self.release_finalized();
        self.store.sweep_metadata();
        match first_err {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }
}

impl<'v, S: Store> Scope<'v, S> {
    /// Roots `value` beyond this scope until [`Scope::unpin`] or [`Vm::unpin`] is called.
    pub fn pin(&self, value: Local) -> Persistent {
        Persistent {
            place: self.store().pin(self.peek(value)),
            #[cfg(debug_assertions)]
            owner: self.vm().owner,
        }
    }

    /// Reads a [`Persistent`] handle into a [`Local`] rooted in this scope.
    pub fn pinned(&self, handle: Persistent) -> Result<Local<'_>, Halt> {
        self.root(self.store().pinned(self.vm().place_of(handle)))
    }

    /// Replaces the value held by `handle`.
    pub fn set_pinned(&self, handle: Persistent, value: Local) {
        self.store().set_pinned(self.vm().place_of(handle), self.peek(value));
    }

    /// Releases `handle` so the collector no longer roots its value.
    pub fn unpin(&self, handle: Persistent) {
        self.store().unpin(self.vm().place_of(handle));
    }

    /// Borrows the Rust state previously attached with [`Vm::set_host_state`].
    pub fn host_state<T: 'static>(&self) -> Option<&'v T> {
        self.vm().host_state::<T>()
    }

    /// Runs loaded program `main` re-entrantly (e.g. from `document.write` or an inline event handler) and roots its
    /// completion value in this scope.
    pub fn run(&self, main: u32) -> Result<Local<'_>, Halt> {
        let value = self.vm().run(main)?;
        self.root(value)
    }

    /// Compiles `source` as an indirect eval script (preserving completion value) and returns its loaded function ID.
    pub fn compile_script(&self, source: &str) -> Result<u32, Halt> {
        let site = sg_bytecode::EvalSite::default();
        let func = self.vm().compile_text(|stack| sg_bytecode::compile_direct_eval(source, &site, stack)).map_err(|e| match e {
            sg_bytecode::CompileError::Syntax(msg) => self.error(crate::ErrorKind::Syntax, &msg),
            sg_bytecode::CompileError::Unsupported(what) => Halt::Unsupported(what),
            sg_bytecode::CompileError::TooDeep => self.range_error("Maximum call stack size exceeded"),
            sg_bytecode::CompileError::TooLarge => Halt::Unsupported("a script this large"),
        })?;
        self.vm().load(&func).map_err(|_| Halt::Unsupported("bytecode verification failed"))
    }

    /// Compiles and instantiates a dynamic function (`Function`, `GeneratorFunction`, `AsyncFunction`, or
    /// `AsyncGeneratorFunction`) from validated `params` and `body` strings (ECMA-262 §20.2.1.1.1). It is code of the
    /// page or of the host as the code that asks for it is.
    pub fn dynamic_function(
        &self,
        kind: sg_bytecode::DynamicFunctionKind,
        params: &str,
        body: &str,
    ) -> Result<Local<'_>, Halt> {
        let func = self.vm().compile_text(|stack| sg_bytecode::compile_dynamic_function(kind, params, body, stack)).map_err(|e| match e {
            sg_bytecode::CompileError::Syntax(msg) => self.error(crate::ErrorKind::Syntax, &msg),
            sg_bytecode::CompileError::Unsupported(what) => Halt::Unsupported(what),
            sg_bytecode::CompileError::TooDeep => self.range_error("Maximum call stack size exceeded"),
            sg_bytecode::CompileError::TooLarge => Halt::Unsupported("a function this large"),
        })?;
        let origin = crate::ScriptOrigin { withheld: self.current_origin().and_then(|o| o.withheld), ..Default::default() };
        let id = self.vm().load_with_origin(&func, origin).map_err(|_| Halt::Unsupported("bytecode verification failed"))?;
        self.run(id)
    }

    /// Roots the global object (`globalThis`) of `realm` in this scope.
    pub fn realm_global(&self, realm: RealmId) -> Result<Local<'_>, Halt> {
        self.root(self.store().realm_global(realm.0))
    }

    /// Roots the module namespace object of linked module `id` in this scope.
    pub fn module_namespace(&self, id: ModuleId) -> Result<Local<'_>, Halt> {
        let ns = self.vm().namespace(id)?;
        self.root(ns)
    }

    /// Allocates an object with an attached Rust payload whose drop is queued until [`Vm::release_finalized`].
    pub fn alloc_host(
        &self,
        proto: Local,
        class: crate::Class,
        slots: u8,
        payload: Box<dyn Any>,
    ) -> Result<Local<'_>, Halt> {
        let cell = self.cell(proto)?;
        let obj = self.store().alloc_host(cell, class, slots, payload).map_err(crate::interp::Failure::halt)?;
        self.root(obj)
    }

    /// Borrows the Rust payload attached to `object`.
    pub fn with_host_data<R>(&self, object: Local, f: impl FnOnce(&dyn Any) -> R) -> Option<R> {
        self.store().with_host_data(self.peek(object), f)
    }

    /// As [`Scope::with_host_data`], for the host object in `object`'s internal `slot`.
    pub fn with_slot_host_data<R>(&self, object: Local, slot: u8, f: impl FnOnce(&dyn Any) -> R) -> Option<R> {
        let holder = self.store().slot(self.peek(object), slot);
        self.store().with_host_data(holder, f)
    }

    /// Detaches and returns the Rust payload owned by `object`.
    pub fn take_host_data(&self, object: Local) -> Option<Box<dyn Any>> {
        self.store().take_host_data(self.peek(object))
    }

    /// Takes ownership of a Rust `Vec<u8>` as a bytes backing without copying.
    pub fn take_bytes(&self, bytes: Vec<u8>) -> Result<Local<'_>, Halt> {
        let b = self.store().take_bytes(bytes).map_err(crate::interp::Failure::halt)?;
        self.root(b)
    }

    pub fn weak_map_get(&self, map: Local, key: Local) -> Result<Option<Local<'_>>, Halt> {
        match self.store().weak_map_get(self.peek(map), self.peek(key)) {
            Some(v) => Ok(Some(self.root(v)?)),
            None => Ok(None),
        }
    }

    pub fn weak_map_set(&self, map: Local, key: Local, value: Local) -> Result<(), Halt> {
        let (mc, kc, vc) = (self.cell(map)?, self.cell(key)?, self.cell(value)?);
        self.store().weak_map_set(mc, kc, vc).map_err(crate::interp::Failure::halt)
    }

    pub fn weak_map_delete(&self, map: Local, key: Local) -> bool {
        self.store().weak_map_delete(self.peek(map), self.peek(key))
    }

    pub fn weak_set_has(&self, set: Local, key: Local) -> bool {
        self.store().weak_set_has(self.peek(set), self.peek(key))
    }

    pub fn weak_set_add(&self, set: Local, key: Local) -> Result<(), Halt> {
        let (sc, kc) = (self.cell(set)?, self.cell(key)?);
        self.store().weak_set_add(sc, kc).map_err(crate::interp::Failure::halt)
    }

    pub fn weak_set_delete(&self, set: Local, key: Local) -> bool {
        self.store().weak_set_delete(self.peek(set), self.peek(key))
    }

    pub fn new_weak_ref(&self, target: Local) -> Result<Local<'_>, Halt> {
        let tc = self.cell(target)?;
        let cell = self.store().new_weak_ref(tc).map_err(crate::interp::Failure::halt)?;
        self.root(cell)
    }

    pub fn weak_ref_deref(&self, cell: Local) -> Result<Option<Local<'_>>, Halt> {
        match self.store().weak_ref_deref(self.peek(cell)) {
            Some(v) => Ok(Some(self.root(v)?)),
            None => Ok(None),
        }
    }

    pub fn new_finalizer_cell(&self, target: Local, registry: Local, held: Local) -> Result<Local<'_>, Halt> {
        let (tc, rc, hc) = (self.cell(target)?, self.cell(registry)?, self.cell(held)?);
        let cell = self.store().new_finalizer_cell(tc, rc, hc).map_err(crate::interp::Failure::halt)?;
        self.root(cell)
    }

    pub fn cancel_finalizer_cell(&self, cell: Local) -> bool {
        self.store().cancel_finalizer_cell(self.peek(cell))
    }

    pub fn is_finalizer_live(&self, cell: Local) -> bool {
        self.store().is_finalizer_live(self.peek(cell))
    }
}
