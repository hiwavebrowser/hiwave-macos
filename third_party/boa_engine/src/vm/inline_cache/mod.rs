use arrayvec::ArrayVec;
use itertools::Itertools;
use std::{cell::Cell, fmt};

use boa_gc::{Finalize, GcRefCell, Trace};

use crate::{
    JsString,
    object::JsPrototype,
    object::shape::{
        Shape, WeakShape,
        slot::{Slot, SlotAttributes},
    },
    property::PropertyKey,
};

#[cfg(test)]
mod tests;

// HIWAVE PATCH (chain-guard): a guard over a prototype chain (IC-ADD-TRANSITION, IC-PROTO-CHAIN).
mod chain_guard;
pub(crate) use chain_guard::ChainGuard;
use chain_guard::CHAIN_GUARD_MAX;

pub(crate) const PIC_CAPACITY: usize = 4;

/// A cached shape-to-slot mapping for a polymorphic inline cache.
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) struct CacheEntry {
    /// A weak reference is kept to the shape to avoid the shape preventing deallocation.
    pub(crate) shape: WeakShape,
    // HIWAVE PATCH (ic-holder): for a slot found on the receiver's prototype, the prototype's
    // shape when the entry was made. The entry is keyed on the receiver's shape alone, which does
    // not change when the prototype's properties do; a hit also requires the prototype's shape now
    // to be this one, so a deleted or redefined prototype property (which gives the prototype a
    // new shape) misses instead of indexing a slot that has moved or gone. Held strongly, so its
    // address cannot be reused by another shape while the entry exists, and the check on a hit
    // is one address comparison; a stale entry is dropped on its next lookup.
    pub(crate) holder: Option<Shape>,
    #[unsafe_ignore_trace]
    pub(crate) slot: Slot,
}

/// An inline cache entry for a property access.
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) struct InlineCache {
    /// The property that is accessed.
    pub(crate) name: JsString,

    /// Multiple cached shape-to-slot entries.
    pub(crate) entries: GcRefCell<ArrayVec<CacheEntry, PIC_CAPACITY>>,

    /// Whether this access site has seen too many shapes and should no longer be cached.
    #[unsafe_ignore_trace]
    pub(crate) megamorphic: Cell<bool>,

    /// HIWAVE PATCH (ic-mono, ic-weak-mono): the site's first cached shape, as its address in
    /// `mono_addr` (0: none) and a WEAK reference (`mono_weak`, a clone of its entry's own weak, so
    /// one ephemeron for both). A hit is that address compare plus a check that the weak is still
    /// alive (`mono_hit`): no list walk, no upgrade, no clone. Alive means the address still belongs
    /// to that shape (boa_gc clears a dead key's weak before freeing it, in the same collection).
    /// Held weakly so a site keeps nothing alive: #1532 held it strongly, which kept the shape's
    /// prototype through every prune of the shape tree (a runner's site kept a dead iframe's realm;
    /// IC-POLY-REGRESS). `mono_holder_addr` is the prototype's shape for a prototype slot (0: own),
    /// kept alive by the mirrored entry's own `holder` while the entry exists; every path that drops
    /// that entry while its shape lives clears the mono. `entries` stays the source of truth.
    pub(crate) mono_weak: GcRefCell<Option<WeakShape>>,
    #[unsafe_ignore_trace]
    mono_addr: Cell<usize>,
    #[unsafe_ignore_trace]
    mono_holder_addr: Cell<usize>,
    #[unsafe_ignore_trace]
    mono_slot: Cell<Option<Slot>>,
    /// HIWAVE PATCH (ic-mono-epoch): the GC epoch (vendored boa_gc's `gc_epoch`) at which the mono
    /// shape was last known alive. While the epoch is unchanged no collection has run, so nothing
    /// has been freed and the shape still owns `mono_addr`: a hit needs no look at the weak.
    #[unsafe_ignore_trace]
    mono_epoch: Cell<u64>,

    /// HIWAVE PATCH (ic-exotic-get): whether `name` is a canonical numeric string (an array index,
    /// `Infinity`, `NaN`, `-0`, `1.5`, ...), the names for which a typed array's [[Get]] reads its
    /// elements and never the prototype, and the only names a mapped arguments object's [[Get]]
    /// can answer from its parameter map. Worked out once here so a hit does not parse the name.
    #[unsafe_ignore_trace]
    pub(crate) numeric_name: bool,
    /// HIWAVE PATCH (ic-add-transition): a cached property ADD at this site (see `AddEntry`).
    pub(crate) add: GcRefCell<Option<AddEntry>>,
    /// HIWAVE PATCH (ic-proto-chain): cached reads found two or more prototypes up (see
    /// `DeepEntry`), one per receiver shape, at most `PIC_CAPACITY`.
    pub(crate) deep: GcRefCell<ArrayVec<DeepEntry, PIC_CAPACITY>>,
    /// HIWAVE PATCH (ic-proto-chain): how many more deep reads this site may record. Each record
    /// walks the chain and makes a guard and weak references on the GC heap, so a site that sees
    /// more receiver shapes than it holds stops recording instead of paying that on every miss.
    #[unsafe_ignore_trace]
    deep_budget: Cell<u8>,
}

/// HIWAVE PATCH (ic-proto-chain): the deep reads a site may record over its life.
const DEEP_RECORD_BUDGET: u8 = 8;

/// HIWAVE PATCH (ic-proto-chain): a read cached at a `GetPropertyByName` site whose property was
/// found two or more prototypes up the receiver's chain: a receiver with shape `recv` reads slot
/// `slot` of the last object `guard` covers (the holder), while `guard` holds over the chain from
/// the receiver's prototype to the holder. Upstream marked such a slot NOT_CACHEABLE, so every
/// DOM wrapper read of `nodeType` / `parentNode` / `getAttribute` (Node.prototype and
/// Element.prototype, 3-4 levels up) walked the chain (IC-PROTO-CHAIN). Only the property's
/// location is cached: the value (or getter) is read from the holder's storage on every hit.
/// `recv` is held weakly, its address trusted while the GC epoch is unchanged, as in `ChainGuard`.
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) struct DeepEntry {
    #[unsafe_ignore_trace]
    recv_addr: usize,
    recv: WeakShape,
    #[unsafe_ignore_trace]
    slot: Slot,
    guard: ChainGuard,
    #[unsafe_ignore_trace]
    epoch: Cell<u64>,
}

/// HIWAVE PATCH (ic-add-transition): a property add cached at a `SetPropertyByName` site: an object
/// with shape `old` that gains this site's name by an ordinary [[Set]] ends with shape `new`, the
/// value in storage slot `index`. Valid while `guard` holds over the chain from the object's
/// prototype (nothing up the chain has gained the name: no setter, no read-only property, no
/// Proxy). Both shapes are held weakly; `old`'s address compare is trusted while the GC epoch is
/// the one at which it was last seen alive, as `ChainGuard` does. Upstream marked every add
/// NOT_CACHEABLE, so each walked the whole [[Set]] path (IC-ADD-TRANSITION).
#[derive(Clone, Debug, Trace, Finalize)]
pub(crate) struct AddEntry {
    #[unsafe_ignore_trace]
    old_addr: usize,
    old: WeakShape,
    new: WeakShape,
    #[unsafe_ignore_trace]
    index: usize,
    guard: ChainGuard,
    #[unsafe_ignore_trace]
    epoch: Cell<u64>,
}

impl fmt::Display for InlineCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "(name:{} entries:", self.name.display_escaped())?;

        if self.megamorphic.get() {
            return write!(f, "(megamorphic))");
        }

        let entries = self.entries.borrow();
        let entries = entries.iter().map(|e| e.shape.to_addr_usize()).format(", ");

        write!(f, "({entries:#x}))")
    }
}

impl InlineCache {
    /// HIWAVE PATCH (ic-proto-chain): if a receiver with `shape` reading this site's name is the
    /// cached deep read, the holder and the slot to read in it.
    pub(crate) fn deep_hit(&self, shape: &Shape) -> Option<(crate::JsObject, Slot)> {
        let entries = self.deep.borrow();
        let addr = shape.to_addr_usize();
        let entry = entries.iter().find(|e| e.recv_addr == addr)?;
        let epoch = boa_gc::gc_epoch();
        if entry.epoch.get() != epoch {
            if !entry.recv.is_alive() {
                return None;
            }
            entry.epoch.set(epoch);
        }
        let holder = entry.guard.holds_to_last(shape.prototype())?;
        Some((holder, entry.slot))
    }

    /// HIWAVE PATCH (ic-proto-chain): record the read the ordinary [[Get]] just made when it found
    /// this site's name two or more prototypes up from a receiver of `shape`. Only for a shared
    /// receiver shape (a unique one gains properties in place, at the same address) and a chain
    /// a prefix `ChainGuard` can cover from the receiver's prototype to the holder.
    pub(crate) fn record_deep(&self, shape: &Shape) {
        let budget = self.deep_budget.get();
        if budget == 0 || self.numeric_name || shape.is_unique() || shape.lookup(&self.name.clone().into()).is_some() {
            return;
        }
        self.deep_budget.set(budget - 1);
        let key: PropertyKey = self.name.clone().into();
        let first = shape.prototype();
        let mut next = first.clone();
        let mut depth = 0;
        while let Some(object) = next {
            depth += 1;
            if depth > CHAIN_GUARD_MAX {
                return;
            }
            let borrowed = object.borrow();
            let s = borrowed.shape();
            if let Some(slot) = s.lookup(&key) {
                drop(borrowed);
                if depth < 2 {
                    return;
                }
                let Some(guard) = ChainGuard::capture_prefix(first, depth) else {
                    return;
                };
                crate::vm::stats::count_ic_deep_record();
                let entry = DeepEntry {
                    recv_addr: shape.to_addr_usize(),
                    recv: shape.into(),
                    slot,
                    guard,
                    epoch: Cell::new(boa_gc::gc_epoch()),
                };
                let mut entries = self.deep.borrow_mut();
                // An entry for this receiver shape whose guard failed is replaced; a new shape takes
                // a free place; with none free the site keeps what it has.
                if let Some(old) = entries.iter_mut().find(|e| e.recv_addr == entry.recv_addr) {
                    *old = entry;
                } else if !entries.is_full() {
                    entries.push(entry);
                } else {
                    self.deep_budget.set(0);
                }
                return;
            }
            next = s.prototype();
        }
    }

    /// HIWAVE PATCH (ic-add-transition): if an object with `shape` (extensible, with `len` values in
    /// storage, prototype `prototype`) gaining this site's name is the cached add, the shape it
    /// ends with and the slot its value goes in.
    pub(crate) fn add_target(&self, shape: &Shape, len: usize, prototype: JsPrototype) -> Option<Shape> {
        let entry = self.add.borrow();
        let entry = entry.as_ref()?;
        if shape.to_addr_usize() != entry.old_addr || len != entry.index {
            return None;
        }
        let epoch = boa_gc::gc_epoch();
        if entry.epoch.get() != epoch {
            if !entry.old.is_alive() {
                return None;
            }
            entry.epoch.set(epoch);
        }
        let new = entry.new.upgrade()?;
        entry.guard.holds(prototype).then_some(new)
    }

    /// HIWAVE PATCH (ic-add-transition): record the add an ordinary [[Set]] just made: an object of
    /// shape `old` gained this site's name and now has shape `new`, the value in slot `index`.
    /// Only a plain add is recorded: both shapes shared (a unique shape changes in place, so old
    /// and new would be one address), the same prototype, the new property a writable,
    /// enumerable, configurable data property in the slot after the old ones, and a chain from
    /// the prototype that a `ChainGuard` can cover with the name absent all the way.
    pub(crate) fn record_add(&self, old: &Shape, new: &Shape, index: usize) {
        if self.numeric_name || old.is_unique() || new.is_unique() || old.to_addr_usize() == new.to_addr_usize() {
            return;
        }
        let prototype = old.prototype();
        let same_prototype = match (&prototype, &new.prototype()) {
            (None, None) => true,
            (Some(a), Some(b)) => crate::JsObject::equals(a, b),
            _ => false,
        };
        if !same_prototype {
            return;
        }
        let key: PropertyKey = self.name.clone().into();
        let Some(slot) = new.lookup(&key) else {
            return;
        };
        let plain = SlotAttributes::WRITABLE | SlotAttributes::ENUMERABLE | SlotAttributes::CONFIGURABLE;
        if slot.index as usize != index
            || slot.attributes.is_accessor_descriptor()
            || !slot.attributes.contains(plain)
        {
            return;
        }
        let Some(guard) = ChainGuard::capture(prototype, Some(&key)) else {
            return;
        };
        *self.add.borrow_mut() = Some(AddEntry {
            old_addr: old.to_addr_usize(),
            old: old.into(),
            new: new.into(),
            index,
            guard,
            epoch: Cell::new(boa_gc::gc_epoch()),
        });
    }

    pub(crate) fn new(name: JsString) -> Self {
        // A canonical numeric string is ToString of a Number: it starts with a digit, `-`, `I`
        // (`Infinity`) or `N` (`NaN`). Every other name, nearly all of them, skips the parse.
        let numeric_name = name
            .code_unit_at(0)
            .is_some_and(|c| matches!(c, 0x30..=0x39 | 0x2D | 0x49 | 0x4E))
            && crate::builtins::typed_array::object::canonical_numeric_index_string(&name)
                .is_some();
        Self {
            name,
            entries: GcRefCell::new(ArrayVec::new()),
            megamorphic: Cell::new(false),
            mono_weak: GcRefCell::new(None),
            mono_addr: Cell::new(0),
            mono_holder_addr: Cell::new(0),
            mono_slot: Cell::new(None),
            mono_epoch: Cell::new(0),
            add: GcRefCell::new(None),
            deep: GcRefCell::new(ArrayVec::new()),
            deep_budget: Cell::new(DEEP_RECORD_BUDGET),
            numeric_name,
        }
    }

    /// HIWAVE PATCH (ic-mono, ic-weak-mono): the slot cached for the site's first shape, when
    /// `shape_addr` is that shape: the address matches and the cached shape is still alive (a dead
    /// one's address may since belong to another shape). For a prototype slot the caller must also
    /// check `mono_holder_addr` against the prototype's shape now (as `get` does).
    ///
    /// HIWAVE PATCH (ic-mono-epoch): "still alive" is the GC epoch unchanged since the shape was last
    /// known alive (no collection, so nothing freed): one load and compare, the shape and its weak
    /// untouched. After a collection the weak is checked once, and a live shape re-records the epoch.
    #[inline(always)]
    pub(crate) fn mono_hit(&self, shape_addr: usize) -> Option<Slot> {
        let addr = self.mono_addr.get();
        if addr == 0 || addr != shape_addr {
            return None;
        }
        let epoch = boa_gc::gc_epoch();
        if self.mono_epoch.get() != epoch {
            if !self.mono_alive_on_hit() {
                return None;
            }
            self.mono_epoch.set(epoch);
        }
        self.mono_slot.get()
    }

    #[inline(always)]
    fn mono_alive(&self) -> bool {
        self.mono_weak.borrow().as_ref().is_some_and(WeakShape::is_alive)
    }

    /// `mono_alive` on the hit path, counted (vm-stats) so a test can see how often a hit pays it.
    #[inline(always)]
    fn mono_alive_on_hit(&self) -> bool {
        crate::vm::stats::count_ic_mono_weak_check();
        self.mono_alive()
    }

    /// HIWAVE PATCH (ic-mono): the prototype shape a prototype-slot hit requires (see `mono_hit`).
    #[inline(always)]
    pub(crate) fn mono_holder_addr(&self) -> usize {
        self.mono_holder_addr.get()
    }

    fn mono_set(&self, shape: &Shape, weak: WeakShape, slot: Slot, holder: Option<&Shape>) {
        *self.mono_weak.borrow_mut() = Some(weak);
        self.mono_addr.set(shape.to_addr_usize());
        // HIWAVE PATCH (ic-mono-epoch): the shape is alive now (the caller holds it).
        self.mono_epoch.set(boa_gc::gc_epoch());
        self.mono_holder_addr
            .set(holder.map_or(0, Shape::to_addr_usize));
        self.mono_slot.set(Some(slot));
    }

    fn mono_clear(&self) {
        self.mono_addr.set(0);
        self.mono_holder_addr.set(0);
        self.mono_slot.set(None);
        *self.mono_weak.borrow_mut() = None;
    }

    /// HIWAVE PATCH (ic-exotic-get): whether a read that hits this cache on `object` is what
    /// `object`'s [[Get]] would do. The cache is keyed on shape, and an exotic object can share an
    /// ordinary object's shape (a Proxy made from `{}`, a typed array and an object created from its
    /// prototype). An ordinary [[Get]] always is; a typed array's and an arguments object's are for
    /// a name that is not numeric (they differ from the ordinary one only for numeric names); a
    /// Proxy's (its `get` trap) and a module namespace's never are.
    #[inline(always)]
    pub(crate) fn hit_is_get(&self, object: &crate::JsObject) -> bool {
        type Get = fn(
            &crate::JsObject,
            &PropertyKey,
            crate::JsValue,
            &mut crate::object::internal_methods::InternalMethodPropertyContext<'_>,
        ) -> crate::JsResult<crate::JsValue>;
        let get = object.vtable().__get__;
        let ordinary: Get = crate::object::internal_methods::ordinary_get;
        if std::ptr::fn_addr_eq(get, ordinary) {
            return true;
        }
        let typed_array: Get = crate::builtins::typed_array::object::typed_array_exotic_get;
        let arguments: Get = crate::builtins::function::arguments::arguments_exotic_get;
        !self.numeric_name
            && (std::ptr::fn_addr_eq(get, typed_array) || std::ptr::fn_addr_eq(get, arguments))
    }

    pub(crate) fn set(&self, shape: &Shape, slot: Slot) {
        if self.megamorphic.get() {
            return;
        }

        // HIWAVE PATCH (ic-holder): a prototype slot is cached with the prototype's shape (see
        // `CacheEntry::holder`). Not on a receiver in dictionary mode: a unique shape takes a new
        // own property in place, without a new shape, so an entry keyed on it would keep answering
        // from the prototype after the receiver gains an own property that shadows it.
        let holder = if slot.attributes.contains(SlotAttributes::PROTOTYPE) {
            if shape.is_unique() {
                return;
            }
            let Some(prototype) = shape.prototype() else {
                return;
            };
            let prototype = prototype.borrow();
            Some(prototype.shape().clone())
        } else {
            None
        };

        // HIWAVE PATCH (ic-holder): the slot was taken when the lookup found the property, but
        // the shapes are taken now, after any getter or setter it ran; one that redefined or
        // deleted its own property leaves a slot that the current shape no longer has there. Cache
        // only if the name still resolves to that slot, with the same attributes, in the shape of
        // the object that holds it.
        let key = PropertyKey::from(self.name.clone());
        let found = holder.as_ref().unwrap_or(shape).lookup(&key);
        let same = |a: SlotAttributes| a.difference(SlotAttributes::INLINE_CACHE_BITS);
        if !found.is_some_and(|found| {
            found.index == slot.index && same(found.attributes) == same(slot.attributes)
        }) {
            return;
        }
        // HIWAVE PATCH (ic-holder): and for a prototype slot, the receiver must still lack the
        // name. A prototype accessor that defines it on the receiver (a memoising getter) gives the
        // receiver a new shape that has it; an entry keyed on that shape would skip the own property.
        if holder.is_some() && shape.lookup(&key).is_some() {
            return;
        }

        let mut entries = self.entries.borrow_mut();

        // HIWAVE PATCH (ic-set-dedupe): one entry per shape. A site that is filled again for a
        // shape it already has (a getter or setter that runs the same site, once per level of
        // recursion; or any fill that follows a hit that fell through) updates that entry. Pushed
        // as new, five fills of one shape would use all four slots and make the site megamorphic
        // for every receiver.
        let shape_addr = shape.to_addr_usize();
        if let Some(entry) = entries
            .iter_mut()
            .find(|e| e.shape.upgrade().is_some_and(|s| s.to_addr_usize() == shape_addr))
        {
            entry.slot = slot;
            entry.holder = holder;
            // HIWAVE PATCH (ic-mono): the fast check mirrors this entry if it is the first shape.
            if self.mono_addr.get() == shape_addr {
                self.mono_set(shape, entry.shape.clone(), slot, entry.holder.as_ref());
            }
            return;
        }

        // HIWAVE PATCH (ic-mono): the site's first shape also gets the one-compare check, and so
        // does the next one filled after it died (ic-weak-mono), so a site does not lose the
        // fast path for good.
        let weak: WeakShape = shape.into();
        if entries.is_empty() || self.mono_addr.get() == 0 || !self.mono_alive() {
            self.mono_set(shape, weak.clone(), slot, holder.as_ref());
        }
        // Add a new entry if there's space.
        if entries
            .try_push(CacheEntry {
                shape: weak,
                holder,
                slot,
            })
            .is_err()
        {
            // Polymorphic cache is full, transition to megamorphic.
            self.megamorphic.set(true);
            entries.clear();
            self.mono_clear();
        }
    }

    /// Returns the cached `(Shape, Slot)` if a matching shape exists in the inline cache.
    ///
    /// Opportunistically cleans up stale weak shape references during lookup.
    pub(crate) fn get(&self, shape: &Shape) -> Option<(Shape, Slot)> {
        if self.megamorphic.get() {
            return None;
        }
        crate::vm::stats::count_ic_list_lookup();

        let mut entries = self.entries.borrow_mut();
        let mut i = 0;
        let mut result = None;
        let shape_addr = shape.to_addr_usize();

        while i < entries.len() {
            if let Some(upgraded) = entries[i].shape.upgrade() {
                if upgraded.to_addr_usize() == shape_addr {
                    // HIWAVE PATCH (ic-holder): a prototype entry hits only while the prototype
                    // still has the shape it had when the entry was made; otherwise the entry is
                    // stale for good and goes.
                    if let Some(holder) = &entries[i].holder {
                        let fresh = upgraded.prototype().is_some_and(|prototype| {
                            holder.to_addr_usize() == prototype.borrow().shape().to_addr_usize()
                        });
                        if !fresh {
                            entries.swap_remove(i);
                            // HIWAVE PATCH (ic-mono): and the fast check, if it mirrored this entry.
                            if self.mono_addr.get() == shape_addr {
                                self.mono_clear();
                            }
                            break;
                        }
                    }
                    result = Some((upgraded, entries[i].slot));
                    break;
                }
                i += 1;
            } else {
                // Opportunistically clean up stale weak shapes.
                entries.swap_remove(i);
            }
        }

        result
    }
}
