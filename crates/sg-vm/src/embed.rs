//! Embedder-facing VM helpers: persistent GC-rooted handles, arbitrary host state for natives, and re-entrant script
//! execution from inside a [`Scope`].

use crate::interp::{Halt, Vm};
use crate::scope::{Local, Scope};
use crate::store::Store;
use std::any::Any;

/// A GC-rooted handle that outlives a [`Scope`] (for kept JS callbacks and host-held references).
///
/// Released explicitly with [`Vm::unpin`] or [`Scope::unpin`]. Using a handle after it has been unpinned panics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Persistent(u32);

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
}
