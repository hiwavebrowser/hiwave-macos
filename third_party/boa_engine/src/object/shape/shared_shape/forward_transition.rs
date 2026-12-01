use std::fmt::Debug;

use boa_gc::{Finalize, Gc, GcRefCell, Trace, WeakGc};
use rustc_hash::FxHashMap;

use crate::object::{ErasedVTableObject, JsPrototype};

use super::{Inner as SharedShapeInner, TransitionKey};

/// Maps transition key type to a [`SharedShapeInner`] transition.
#[derive(Debug, Trace, Finalize)]
struct TransitionMap<T: Debug + Trace + Finalize> {
    map: FxHashMap<T, WeakGc<SharedShapeInner>>,

    /// This counts the number of insertions after a prune operation.
    insertion_count_since_prune: u8,
}

impl<T: Debug + Trace + Finalize> Default for TransitionMap<T> {
    fn default() -> Self {
        Self {
            map: FxHashMap::default(),
            insertion_count_since_prune: 0,
        }
    }
}

impl<T: Debug + Trace + Finalize> TransitionMap<T> {
    fn get_and_increment_count(&mut self) -> u8 {
        let result = self.insertion_count_since_prune;

        // NOTE(HalidOdat): This is done so it overflows to 0, on every 256 insertion
        // operations. Fulfills the prune condition every 256 insertions.
        self.insertion_count_since_prune = self.insertion_count_since_prune.wrapping_add(1);

        result
    }
}

/// HIWAVE PATCH (proto-transition-weak): the prototype transitions of a
/// shape, keyed weakly by the prototype.
///
/// Upstream keys a `TransitionMap<JsPrototype>` by the prototype itself,
/// held strongly, with only the shape weak. The root shape lives as long as
/// the `Context`, and every realm's intrinsics change their objects'
/// prototype off it, so each realm's prototypes (and through them the whole
/// realm) stayed reachable for the life of the `Context`: no realm was ever
/// collected. Here the prototype is the key of an ephemeron table (the one
/// a JavaScript `WeakMap` uses): it keeps neither the prototype nor the
/// shape alive, and an entry whose prototype is collected goes with the
/// sweep.
#[derive(Trace, Finalize)]
struct PrototypeTransitions {
    /// The transition to a `null` prototype.
    null: Option<WeakGc<SharedShapeInner>>,
    by_object: boa_gc::WeakMap<ErasedVTableObject, WeakGc<SharedShapeInner>>,
}

impl Debug for PrototypeTransitions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrototypeTransitions")
            .field("null", &self.null)
            .finish_non_exhaustive()
    }
}

/// The internal representation of [`ForwardTransition`].
#[derive(Default, Debug, Trace, Finalize)]
struct Inner {
    properties: Option<Box<TransitionMap<TransitionKey>>>,
    prototypes: Option<Box<PrototypeTransitions>>,
}

/// Holds a forward reference to a previously created transition.
///
/// The reference is weak, therefore it can be garbage collected, if it's not in use.
#[derive(Default, Debug, Trace, Finalize)]
pub(super) struct ForwardTransition {
    inner: GcRefCell<Inner>,
}

impl ForwardTransition {
    /// Insert a property transition.
    pub(super) fn insert_property(&self, key: TransitionKey, value: &Gc<SharedShapeInner>) {
        let mut this = self.inner.borrow_mut();
        let properties = this.properties.get_or_insert_with(Box::default);

        if properties.get_and_increment_count() == u8::MAX {
            properties.map.retain(|_, v| v.is_upgradable());
        }

        properties.map.insert(key, WeakGc::new(value));
    }

    /// Insert a prototype transition (HIWAVE PATCH proto-transition-weak:
    /// keyed weakly, see [`PrototypeTransitions`]).
    pub(super) fn insert_prototype(&self, key: JsPrototype, value: &Gc<SharedShapeInner>) {
        let mut this = self.inner.borrow_mut();
        let prototypes = this.prototypes.get_or_insert_with(|| {
            Box::new(PrototypeTransitions {
                null: None,
                by_object: boa_gc::WeakMap::new(),
            })
        });
        match key {
            None => prototypes.null = Some(WeakGc::new(value)),
            Some(prototype) => prototypes.by_object.insert(prototype.inner(), WeakGc::new(value)),
        }
    }

    /// Get a property transition, return [`None`] otherwise.
    pub(super) fn get_property(&self, key: &TransitionKey) -> Option<WeakGc<SharedShapeInner>> {
        let this = self.inner.borrow();
        let transitions = this.properties.as_ref()?;
        transitions.map.get(key).cloned()
    }

    /// Get a prototype transition, return [`None`] otherwise.
    pub(super) fn get_prototype(&self, key: &JsPrototype) -> Option<WeakGc<SharedShapeInner>> {
        let this = self.inner.borrow();
        let transitions = this.prototypes.as_ref()?;
        match key {
            None => transitions.null.clone(),
            Some(prototype) => {
                let entry = transitions.by_object.get(prototype.inner())?;
                entry.value().map(|shape| shape.clone())
            }
        }
    }

    /// Prunes the [`WeakGc`]s that have been garbage collected.
    pub(super) fn prune_property_transitions(&self) {
        let mut this = self.inner.borrow_mut();
        let Some(transitions) = this.properties.as_deref_mut() else {
            return;
        };

        transitions.insertion_count_since_prune = 0;
        transitions.map.retain(|_, v| v.is_upgradable());
    }


    #[cfg(test)]
    pub(crate) fn property_transitions_count(&self) -> (usize, u8) {
        let this = self.inner.borrow();
        this.properties.as_ref().map_or((0, 0), |transitions| {
            (
                transitions.map.len(),
                transitions.insertion_count_since_prune,
            )
        })
    }

}
