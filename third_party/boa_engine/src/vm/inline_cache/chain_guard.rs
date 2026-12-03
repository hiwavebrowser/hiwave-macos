//! HIWAVE PATCH (chain-guard): a guard over a prototype chain, for inline caches that depend on
//! more than the receiver's own shape (IC-ADD-TRANSITION: a property add may skip the [[Set]] walk
//! only while no object up the chain has gained the name; IC-PROTO-CHAIN: a read found N levels up
//! may skip the walk only while the objects below the holder still lack it).
//!
//! A guard records, for each object from a starting prototype to the end of the chain, the address
//! of that object's shape and, for a unique (dictionary-mode) shape, its in-place change count
//! (`UniqueShape::version`). It holds every shape WEAKLY: a chain an inline cache once walked must
//! not keep a dropped frame's realm alive (#1532, #1578). The address compare is trusted while the
//! GC epoch is the one at which the shapes were last seen alive (a collection bumps the epoch
//! before it frees anything); after a collection each weak is checked once, and a dead shape fails
//! the guard (its address may belong to another shape now).
//!
//! What a held guard proves: every object on the chain has the shape (and, if unique, the layout)
//! it had when the guard was taken. A shape names the object's properties, their attributes and its
//! prototype, so a property added, removed or redefined anywhere on the chain, an accessor
//! installed, a `setPrototypeOf`, or an object going dictionary-mode all fail it.

use std::cell::Cell;

use boa_gc::{Finalize, Trace};

use crate::{
    JsObject, JsResult,
    object::{
        JsPrototype,
        internal_methods::InternalMethodPropertyContext,
        shape::{Shape, WeakShape},
    },
    property::{PropertyDescriptor, PropertyKey},
    value::JsValue,
};

/// The longest chain a guard covers; a longer one is not cached.
pub(crate) const CHAIN_GUARD_MAX: usize = 8;

/// One object of a guarded chain: its shape, by address and weakly, and a unique shape's version.
#[derive(Clone, Debug, Trace, Finalize)]
struct Link {
    #[unsafe_ignore_trace]
    addr: usize,
    weak: WeakShape,
    #[unsafe_ignore_trace]
    version: Option<u64>,
}

/// A guard over the chain from a starting prototype to its end (see the module docs).
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) struct ChainGuard {
    links: Vec<Link>,
    /// The GC epoch at which every link's shape was last known alive.
    #[unsafe_ignore_trace]
    epoch: Cell<u64>,
}

/// Whether `object` looks its own properties up and sets them the ordinary way, so that its shape
/// alone says whether it has a property of a given name and what [[Set]] does with it there. A
/// Proxy, for one, does not.
fn is_plain(object: &JsObject) -> bool {
    let get_own: fn(
        &JsObject,
        &PropertyKey,
        &mut InternalMethodPropertyContext<'_>,
    ) -> JsResult<Option<PropertyDescriptor>> = crate::object::internal_methods::ordinary_get_own_property;
    let set: fn(&JsObject, PropertyKey, JsValue, JsValue, &mut InternalMethodPropertyContext<'_>) -> JsResult<bool> =
        crate::object::internal_methods::ordinary_set;
    let vtable = object.vtable();
    std::ptr::fn_addr_eq(vtable.__get_own_property__, get_own) && std::ptr::fn_addr_eq(vtable.__set__, set)
}

impl ChainGuard {
    /// A guard over the chain from `first` to its end, if every object on it is plain (see
    /// `is_plain`), the chain has at most `CHAIN_GUARD_MAX` objects, and, when `absent` is given,
    /// none of them has a property of that name. `None` otherwise (the site is not cached).
    pub(crate) fn capture(first: JsPrototype, absent: Option<&PropertyKey>) -> Option<Self> {
        let mut links = Vec::new();
        let mut next = first;
        while let Some(object) = next {
            if links.len() == CHAIN_GUARD_MAX || !is_plain(&object) {
                return None;
            }
            let borrowed = object.borrow();
            let shape: &Shape = borrowed.shape();
            if let Some(key) = absent
                && shape.lookup(key).is_some()
            {
                return None;
            }
            links.push(Link {
                addr: shape.to_addr_usize(),
                weak: shape.into(),
                version: shape.unique_version(),
            });
            next = shape.prototype();
        }
        Some(Self { links, epoch: Cell::new(boa_gc::gc_epoch()) })
    }

    /// HIWAVE PATCH (ic-proto-chain): a guard over `receiver` and the `steps` objects above it, up
    /// to and including the one a read found its slot on (the holder), if each is plain and there are
    /// at most `CHAIN_GUARD_MAX` of them. Nothing above the holder is recorded: it cannot change what
    /// the read finds. A shape names its object's prototype, so while every link holds, the walk
    /// from `receiver` reaches the same objects, the ones below the holder still lack the name, and
    /// the holder still has the slot. `None` otherwise (the read is not cached).
    pub(crate) fn capture_n(receiver: &JsObject, steps: u8) -> Option<Self> {
        let count = usize::from(steps) + 1;
        if count > CHAIN_GUARD_MAX {
            return None;
        }
        let mut links = Vec::with_capacity(count);
        let mut next = Some(receiver.clone());
        while links.len() < count {
            let object = next?;
            if !is_plain(&object) {
                return None;
            }
            let borrowed = object.borrow();
            let shape: &Shape = borrowed.shape();
            links.push(Link {
                addr: shape.to_addr_usize(),
                weak: shape.into(),
                version: shape.unique_version(),
            });
            next = shape.prototype();
        }
        Some(Self { links, epoch: Cell::new(boa_gc::gc_epoch()) })
    }

    /// HIWAVE PATCH (ic-proto-chain): for a guard from `capture_n`, the holder (the last guarded
    /// object), if every object from `receiver` up to it still has the shape (and unique version)
    /// recorded. `None`: the read takes the full [[Get]].
    pub(crate) fn holder_n(&self, receiver: &JsObject) -> Option<JsObject> {
        let epoch = boa_gc::gc_epoch();
        if self.epoch.get() != epoch {
            if !self.links.iter().all(|link| link.weak.is_alive()) {
                return None;
            }
            self.epoch.set(epoch);
        }
        let (last, below) = self.links.split_last()?;
        let mut object = receiver.clone();
        for link in below {
            let next = {
                let borrowed = object.borrow();
                let shape = borrowed.shape();
                if shape.to_addr_usize() != link.addr || shape.unique_version() != link.version {
                    return None;
                }
                shape.prototype()?
            };
            object = next;
        }
        {
            let borrowed = object.borrow();
            let shape = borrowed.shape();
            if shape.to_addr_usize() != last.addr || shape.unique_version() != last.version {
                return None;
            }
        }
        Some(object)
    }

    /// Whether every object from `first` still has the shape (and unique version) recorded, and the
    /// chain still ends after the last of them.
    pub(crate) fn holds(&self, first: JsPrototype) -> bool {
        let epoch = boa_gc::gc_epoch();
        if self.epoch.get() != epoch {
            if !self.links.iter().all(|link| link.weak.is_alive()) {
                return false;
            }
            self.epoch.set(epoch);
        }
        let mut next = first;
        for link in &self.links {
            let Some(object) = next else {
                return false;
            };
            let borrowed = object.borrow();
            let shape = borrowed.shape();
            if shape.to_addr_usize() != link.addr || shape.unique_version() != link.version {
                return false;
            }
            next = shape.prototype();
        }
        next.is_none()
    }
}
