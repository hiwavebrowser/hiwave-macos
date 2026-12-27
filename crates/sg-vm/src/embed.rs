//! Embedder-facing VM helpers: persistent GC-rooted handles, arbitrary host state for natives, re-entrant script
//! execution from inside a [`Scope`], and multiple realms in one heap.

use crate::interp::{Halt, Vm};
use crate::scope::{Local, Scope};
use crate::store::Store;
use std::any::Any;

/// A GC-rooted handle that outlives a [`Scope`] (for kept JS callbacks and host-held references).
///
/// Released explicitly with [`Vm::unpin`] or [`Scope::unpin`]. Using a handle after it has been unpinned panics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Persistent(u32);

/// Identifies a JavaScript realm inside a [`Vm`] (all realms share one heap, symbol registry, and microtask queue).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RealmId(pub(crate) u32);

impl RealmId {
    /// The initial realm created by [`Vm::new`].
    pub const MAIN: RealmId = RealmId(0);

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
    /// Attaches arbitrary Rust state reachable from native callbacks via [`Scope::host_state`].
    pub fn set_host_state<T: 'static>(&mut self, state: T) {
        self.around.state = Some(Box::new(state));
    }

    /// Borrows the Rust state previously attached with [`Vm::set_host_state`].
    pub fn host_state<T: 'static>(&self) -> Option<&T> {
        self.around.state.as_deref().and_then(<dyn Any>::downcast_ref::<T>)
    }

    /// Releases a [`Persistent`] handle so the collector no longer roots its value.
    pub fn unpin(&self, handle: Persistent) {
        self.store.unpin(handle.0);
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
        let id = self.store.new_realm();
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

    /// Runs `f` with `realm` active, restoring the previous realm on return or unwind.
    pub fn with_realm<R>(&self, realm: RealmId, f: impl FnOnce() -> R) -> R {
        let _guard = RealmGuard::enter(&self.store, realm.0);
        f()
    }

    /// Runs loaded program `main` in `realm` (the same loaded program may be run in any realm).
    pub fn run_in_realm(&self, realm: RealmId, main: u32) -> Result<S::V, Halt> {
        self.with_realm(realm, || self.run(main))
    }

    /// Drops `realm`, releasing its intrinsics and global table so GC can collect closed frames.
    /// Panics if `realm` is [`RealmId::MAIN`] or currently active.
    pub fn drop_realm(&self, realm: RealmId) {
        self.store.drop_realm(realm.0);
    }
}

impl<'v, S: Store> Scope<'v, S> {
    /// Roots `value` beyond this scope until [`Scope::unpin`] or [`Vm::unpin`] is called.
    pub fn pin(&self, value: Local) -> Persistent {
        Persistent(self.store().pin(self.peek(value)))
    }

    /// Reads a [`Persistent`] handle into a [`Local`] rooted in this scope.
    pub fn pinned(&self, handle: Persistent) -> Result<Local<'_>, Halt> {
        self.root(self.store().pinned(handle.0))
    }

    /// Replaces the value held by `handle`.
    pub fn set_pinned(&self, handle: Persistent, value: Local) {
        self.store().set_pinned(handle.0, self.peek(value));
    }

    /// Releases `handle` so the collector no longer roots its value.
    pub fn unpin(&self, handle: Persistent) {
        self.store().unpin(handle.0);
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

    /// Roots the global object (`globalThis`) of `realm` in this scope.
    pub fn realm_global(&self, realm: RealmId) -> Result<Local<'_>, Halt> {
        self.root(self.store().realm_global(realm.0))
    }
}
