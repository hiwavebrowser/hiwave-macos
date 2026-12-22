//! sg-heap: the managed heap (SG1, see docs/design/SG1-VALUES-HEAP.md sections 4 to 6 and 8).
//!
//! A copying nursery in front of an old space. Objects move, so nothing outside this crate ever holds an
//! address: callers hold a [`Local`], an index into a stack of root slots that the collector rewrites. The
//! old space is collected by mark-sweep; objects in it stay where they are.
//!
//! This crate and the executable-memory module are the only places unsafe code is allowed; each use carries a
//! SAFETY comment and runs under the collector's stress mode.
#![deny(unsafe_op_in_unsafe_fn)]

mod handles;
mod old;
mod space;
mod value;

pub use handles::{Escapable, Global, Local, Scope};
pub use value::{BIGINT, OBJECT, STRING, SYMBOL};

use old::OldSpace;
use space::Space;
use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::rc::Rc;

/// A 64-bit value the heap can store: an immediate, or a pointer to a heap object.
///
/// The collector knows the encoding only through this trait. `sg_value::Value` implements it, in `value.rs`.
///
/// # Safety
///
/// The heap dereferences what `addr` returns, so for every `kind` and every `a` that is a multiple of 8 below
/// 2^48: `from_bits(w.bits())` is `w`; `pointer(kind, a).addr()` is `Some(a)`; and `EMPTY.addr()` is `None`.
/// Every method is a pure function of its arguments: it never panics, never calls back into the heap, and gives
/// the same answer for the same bits.
pub unsafe trait Word: Copy {
    /// What a new object's slots hold (`undefined`).
    const EMPTY: Self;
    fn bits(self) -> u64;
    fn from_bits(bits: u64) -> Self;
    /// A pointer to the object at `addr`, whose header holds `kind`.
    fn pointer(kind: u16, addr: u64) -> Self;
    /// The object's address, or `None` for an immediate.
    fn addr(self) -> Option<u64>;
}

/// Why an allocation failed. The heap is still usable; the caller decides what to throw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfMemory;

/// The most slots one object can have (1 GiB of them).
pub const MAX_SLOTS: u32 = 1 << 27;

/// Heap sizes and the stress mode.
#[derive(Clone, Copy, Debug)]
pub struct Config {
    /// Bytes in each of the two nursery semispaces.
    pub nursery_bytes: usize,
    /// Allocation fails when a full collection leaves the old space holding more memory than this, the holes in
    /// its pages included. A scavenge may pass it by what it promotes.
    pub max_old_bytes: usize,
    /// The old space is first collected when it holds this much. After that, at twice what the last collection
    /// kept, and never below this.
    pub first_old_collection_bytes: usize,
    /// Collect every space before every Nth allocation, and poison what is freed; 0 is off.
    pub stress: u32,
}

impl Default for Config {
    fn default() -> Self {
        Config { nursery_bytes: 1 << 20, max_old_bytes: 4 << 30, first_old_collection_bytes: 16 << 20, stress: 0 }
    }
}

/// Collector work since the heap was made. The names match `sg-bench`'s `GcCounters`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub allocations: u64,
    pub allocated_bytes: u64,
    pub collections_young: u64,
    pub collections_old: u64,
    /// Bytes copied to the other semispace.
    pub bytes_copied: u64,
    /// Bytes moved to the old space.
    pub bytes_promoted: u64,
    /// Bytes marked live by old collections, young objects included.
    pub bytes_traced: u64,
    /// Bytes of dead objects in the old space that its collections freed.
    pub bytes_swept: u64,
    /// The most bytes any one collection kept alive.
    pub peak_survivor_bytes: u64,
}

/// Header word, then the shape word SG2 will use, then the slots.
const HEADER_WORDS: usize = 2;
/// Objects above this many bytes are allocated in the old space, in a mapping of their own.
const LARGE_BYTES: usize = 64 << 10;
const PAGE_BYTES: usize = 256 << 10;
/// Written over a semispace after a scavenge in stress mode. As a header it has the forwarding bit set.
const POISON: u64 = 0xDEAD_BEEF_DEAD_BEEF;

/// Header bits: forwarded (the rest is the new address), then "survived one scavenge", then "in the remembered
/// set", then "marked", which is set only while a collection runs. `old.rs` has one more. The kind is bits 16 to 31
/// and the slot count bits 32 to 63.
const FORWARDED: u64 = 1;
const AGED: u64 = 1 << 1;
const REMEMBERED: u64 = 1 << 2;
const MARKED: u64 = 1 << 3;

const fn header(kind: u16, slots: u32) -> u64 {
    (slots as u64) << 32 | (kind as u64) << 16
}

const fn header_kind(header: u64) -> u16 {
    (header >> 16) as u16
}

const fn header_slots(header: u64) -> usize {
    (header >> 32) as usize
}

/// One thread's heap. It is neither `Send` nor `Sync`.
pub struct Heap<W: Word> {
    /// The semispace that allocates, and the empty one a scavenge copies into.
    active: RefCell<Space>,
    idle: RefCell<Space>,
    old: RefCell<OldSpace>,
    /// The old space is collected before an allocation once it holds more than this.
    collect_at: Cell<usize>,
    /// Root slots. Every pointer in here is to a live object of this heap.
    roots: RefCell<Vec<W>>,
    globals: Rc<RefCell<handles::GlobalSlots<W>>>,
    /// Set while the embedder's edge function may run.
    collecting: Cell<bool>,
    /// Open scopes; only the innermost may add roots.
    depth: Cell<usize>,
    /// Old objects that may point into the nursery, each once (its `REMEMBERED` bit is set).
    remembered: RefCell<Vec<u64>>,
    counters: Cell<Counters>,
    config: Config,
    until_stress: Cell<u32>,
    not_send: PhantomData<*mut ()>,
}

impl<W: Word> Heap<W> {
    /// Panics if the nursery cannot be allocated.
    pub fn new(config: Config) -> Self {
        let words = (config.nursery_bytes / 8).max(HEADER_WORDS);
        let semispace = || RefCell::new(Space::new(words).expect("no memory for the nursery"));
        Heap {
            active: semispace(),
            idle: semispace(),
            old: RefCell::default(),
            collect_at: Cell::new(config.first_old_collection_bytes),
            roots: RefCell::new(Vec::new()),
            globals: Rc::default(),
            collecting: Cell::new(false),
            depth: Cell::new(0),
            remembered: RefCell::new(Vec::new()),
            counters: Cell::new(Counters::default()),
            config,
            until_stress: Cell::new(config.stress),
            not_send: PhantomData,
        }
    }

    pub fn counters(&self) -> Counters {
        self.counters.get()
    }

    /// Bytes in use in every space, garbage included.
    pub fn used_bytes(&self) -> usize {
        self.active.borrow().used_bytes() + self.old.borrow().used_bytes()
    }

    /// Bytes of memory the old space has from the system, free chunks included.
    pub fn old_mapped_bytes(&self) -> usize {
        self.old.borrow().mapped_bytes()
    }

    /// Allocates an object with every slot `EMPTY` and returns its address. May collect.
    fn alloc_raw(&self, kind: u16, slots: u32) -> Result<u64, OutOfMemory> {
        assert!(!self.collecting.get(), "an allocation from inside a collection");
        let words = HEADER_WORDS + slots as usize;
        if slots > MAX_SLOTS {
            return Err(OutOfMemory);
        }
        if self.stress_due() || self.old.borrow().used_bytes() > self.collect_at.get() {
            self.collect();
        }
        if self.over_limit(words) {
            self.collect();
            if self.over_limit(words) {
                return Err(OutOfMemory);
            }
        }
        let addr = self.bump(words)?;
        let mut counters = self.counters.get();
        counters.allocations += 1;
        counters.allocated_bytes += words as u64 * 8;
        self.counters.set(counters);
        // SAFETY: `bump` returned `words` unused words at `addr`, inside a space this heap owns.
        unsafe {
            space::write(addr, header(kind, slots));
            space::write(addr + 8, 0);
            for i in HEADER_WORDS..words {
                space::write(addr + i as u64 * 8, W::EMPTY.bits());
            }
        }
        Ok(addr)
    }

    /// Whether the old space holds more memory than its limit, or would with a large object of `words` words.
    /// Mapped memory, not live bytes: nothing compacts yet, so a page with one live object is held whole.
    fn over_limit(&self, words: usize) -> bool {
        let large = if words * 8 > LARGE_BYTES { words * 8 } else { 0 };
        self.old.borrow().mapped_bytes() + large > self.config.max_old_bytes
    }

    fn stress_due(&self) -> bool {
        if self.config.stress == 0 {
            return false;
        }
        let left = self.until_stress.get() - 1;
        self.until_stress.set(if left == 0 { self.config.stress } else { left });
        left == 0
    }

    fn bump(&self, words: usize) -> Result<u64, OutOfMemory> {
        if words * 8 > LARGE_BYTES || words > self.active.borrow().words() {
            return self.old.borrow_mut().alloc(words);
        }
        if let Some(addr) = self.active.borrow_mut().bump(words) {
            return Ok(addr);
        }
        self.scavenge();
        // Survivors can fill the new semispace; the object is then old from birth.
        let addr = self.active.borrow_mut().bump(words);
        addr.map_or_else(|| self.old.borrow_mut().alloc(words), Ok)
    }

    /// The header of a live object.
    fn header_of(&self, addr: u64) -> u64 {
        // SAFETY: `addr` comes from a root slot, or from the collector while it visits live objects, and the
        // collector keeps every root slot pointing at a live object.
        let header = unsafe { space::read(addr) };
        debug_assert_eq!(header & FORWARDED, 0, "a root slot points at an object that has moved");
        header
    }

    /// The address of slot `index` of a live object; panics past the end.
    fn slot(&self, object: u64, index: u32) -> u64 {
        let slots = header_slots(self.header_of(object));
        assert!((index as usize) < slots, "slot {index} of an object with {slots}");
        object + (HEADER_WORDS as u64 + u64::from(index)) * 8
    }

    fn load_raw(&self, object: u64, index: u32) -> W {
        let slot = self.slot(object, index);
        // SAFETY: `slot` checked the index, and slots always hold the bits of a `W`.
        W::from_bits(unsafe { space::read(slot) })
    }

    /// The only way a value gets into an object after it is allocated, so the only write barrier.
    fn store_raw(&self, object: u64, index: u32, value: W) {
        let slot = self.slot(object, index);
        // SAFETY: `slot` checked the index.
        unsafe { space::write(slot, value.bits()) };
        let Some(target) = value.addr() else { return };
        let active = self.active.borrow();
        if active.contains(target) && !active.contains(object) {
            let header = self.header_of(object);
            if header & REMEMBERED == 0 {
                // SAFETY: `object` is live, and its header is its first word.
                unsafe { space::write(object, header | REMEMBERED) };
                self.remembered.borrow_mut().push(object);
            }
        }
    }

    /// Root slots a collection scans: the open scopes' and the globals'.
    pub fn root_slots(&self) -> usize {
        self.roots.borrow().len() + self.globals.borrow().values.len()
    }

    /// The second header word of a live object.
    fn meta_of(&self, object: u64) -> u64 {
        self.header_of(object);
        // SAFETY: as in `header_of`; every object has two header words.
        unsafe { space::read(object + 8) }
    }

    /// Calls `f` with the kind and the shape word of every object in the heap, dead ones included until they are
    /// collected. Panics if `f` allocates.
    pub fn for_each_meta(&self, mut f: impl FnMut(u16, u64)) {
        // Held for the whole walk, so an allocation from inside `f` panics on its own borrow.
        let (active, old) = (self.active.borrow(), self.old.borrow());
        // The nursery is a row of objects from its start: nothing but `bump` moves its top.
        let mut object = active.start();
        while object < active.top() {
            // SAFETY: `object` is the header of an object in the nursery.
            let header = unsafe { space::read(object) };
            // SAFETY: its second word.
            f(header_kind(header), unsafe { space::read(object + 8) });
            object += (HEADER_WORDS + header_slots(header)) as u64 * 8;
        }
        // SAFETY: `for_each_object` passes the addresses of objects' headers, which have two words.
        old.for_each_object(|object| unsafe { f(header_kind(space::read(object)), space::read(object + 8)) });
    }

    /// As `collect`, for an embedder whose objects keep other objects alive through their shape word. `edge` is
    /// called with the kind and shape word of every object that is reached, and may name one global that the
    /// object keeps alive. A weak global is a root only if an edge names it; one that nothing reached is emptied.
    /// Its object is freed here if it is old, and by the next scavenge if it is young.
    /// The process aborts if `edge` panics, allocates, or names a global of another heap.
    pub fn collect_with<'e>(&self, edge: impl FnMut(u16, u64) -> Option<&'e handles::Global<W>>)
    where
        W: 'e,
    {
        let mut edge = edge;
        self.collect_all(Some(&mut |kind, meta| {
            let global = edge(kind, meta)?;
            Some(global.index_in(&self.globals).expect("an edge to a global of another heap"))
        }));
    }

    /// Collects everything: a scavenge, then a mark-sweep of the old space.
    pub fn collect(&self) {
        self.collect_all(None);
    }

    fn collect_all(&self, edge: Option<Edge>) {
        self.scavenge();
        let guard = AbortOnUnwind;
        self.collecting.set(true);
        let traced = self.mark(edge);
        self.collecting.set(false);
        // A dead holder's memory is about to be free: nothing may scan it again.
        self.remembered.borrow_mut().retain(|&object| self.is_marked(object));
        self.unmark_nursery();
        let mut old = self.old.borrow_mut();
        let swept = old.sweep(self.config.stress != 0);
        self.collect_at.set(self.config.first_old_collection_bytes.max(old.used_bytes() * 2));

        let mut counters = self.counters.get();
        counters.collections_old += 1;
        counters.bytes_traced += traced;
        counters.bytes_swept += swept as u64;
        counters.peak_survivor_bytes = counters.peak_survivor_bytes.max(traced);
        self.counters.set(counters);
        std::mem::forget(guard);
    }

    /// Marks everything the roots reach, in every space, and returns its bytes. With `edge`, weak globals are not
    /// roots, objects reach the globals their edges name, and a weak global left unreached is emptied.
    fn mark(&self, mut edge: Option<Edge>) -> u64 {
        let mut found: Vec<u64> = Vec::new();
        let mut bytes = 0;
        for root in self.roots.borrow().iter() {
            bytes += mark_target(*root, &mut found);
        }
        {
            let globals = self.globals.borrow();
            for (root, weak) in globals.values.iter().zip(&globals.weak) {
                if edge.is_none() || !weak {
                    bytes += mark_target(*root, &mut found);
                }
            }
        }
        while let Some(object) = found.pop() {
            let header = self.header_of(object);
            if let Some(edge) = &mut edge {
                // SAFETY: a live object has a second header word.
                let meta = unsafe { space::read(object + 8) };
                // No borrow is held while the embedder's code runs. The slot it names is read after it returns.
                if let Some(index) = edge(header_kind(header), meta) {
                    bytes += mark_target(self.globals.borrow().values[index], &mut found);
                }
            }
            let slots = header_slots(header) as u64;
            for i in 0..slots {
                // SAFETY: the slot is inside a live object, and slots always hold the bits of a `W`.
                let value = W::from_bits(unsafe { space::read(object + (HEADER_WORDS as u64 + i) * 8) });
                bytes += mark_target(value, &mut found);
            }
        }
        if edge.is_some() {
            let mut globals = self.globals.borrow_mut();
            let globals = &mut *globals;
            for (value, _) in globals.values.iter_mut().zip(&globals.weak).filter(|(_, &weak)| weak) {
                if value.addr().is_some_and(|object| !self.is_marked(object)) {
                    *value = W::EMPTY;
                }
            }
        }
        bytes
    }

    fn is_marked(&self, object: u64) -> bool {
        self.header_of(object) & MARKED != 0
    }

    /// The scavenge left the nursery's objects in a row from its start.
    fn unmark_nursery(&self) {
        let active = self.active.borrow();
        let mut object = active.start();
        while object < active.top() {
            let header = self.header_of(object);
            // SAFETY: `object` is the header of an object in the nursery.
            unsafe { space::write(object, header & !MARKED) };
            object += (HEADER_WORDS + header_slots(header)) as u64 * 8;
        }
    }

    /// Collects the nursery: copies what the roots and the remembered set reach, promoting second survivors.
    /// Aborts the process if there is no memory to promote into: half the objects have moved by then.
    pub fn scavenge(&self) {
        let guard = AbortOnUnwind;
        let from = self.active.borrow();
        let mut to = self.idle.borrow_mut();
        let mut pass = Scavenge {
            heap: self,
            from: &from,
            to: &mut to,
            promoted: Vec::new(),
            copied_bytes: 0,
            promoted_bytes: 0,
        };
        for root in self.roots.borrow_mut().iter_mut() {
            *root = pass.forward(*root);
        }
        for root in self.globals.borrow_mut().values.iter_mut() {
            *root = pass.forward(*root);
        }
        let mut remembered = self.remembered.take();
        remembered.retain(|&object| pass.scan_old(object));
        let mut scan = pass.to.start();
        loop {
            if scan < pass.to.top() {
                scan = pass.scan(scan).0;
            } else if let Some(object) = pass.promoted.pop() {
                if pass.scan_old(object) {
                    remembered.push(object);
                }
            } else {
                break;
            }
        }
        let (copied, promoted) = (pass.copied_bytes, pass.promoted_bytes);
        self.remembered.replace(remembered);

        let mut counters = self.counters.get();
        counters.collections_young += 1;
        counters.bytes_copied += copied;
        counters.bytes_promoted += promoted;
        counters.peak_survivor_bytes = counters.peak_survivor_bytes.max(copied + promoted);
        self.counters.set(counters);

        drop((from, to));
        self.active.swap(&self.idle);
        let mut idle = self.idle.borrow_mut();
        idle.reset();
        if self.config.stress != 0 {
            idle.fill(POISON);
        }
        std::mem::forget(guard);
    }
}

/// Marks the object `value` points at and adds it to `found`; its bytes, or 0 if there was nothing to do.
fn mark_target<W: Word>(value: W, found: &mut Vec<u64>) -> u64 {
    let Some(object) = value.addr() else { return 0 };
    // SAFETY: a pointer in a root or a live object's slot is to a live object, which starts with its header.
    let header = unsafe { space::read(object) };
    if header & MARKED != 0 {
        return 0;
    }
    // SAFETY: as above.
    unsafe { space::write(object, header | MARKED) };
    found.push(object);
    (HEADER_WORDS + header_slots(header)) as u64 * 8
}

/// What `Heap::collect_with` asks of each object it reaches: the slot of a global the object keeps alive.
type Edge<'a> = &'a mut dyn FnMut(u16, u64) -> Option<usize>;

/// Aborts if a panic unwinds through a collection. Forwarded or marked headers are left behind then, and a caller
/// that catches the panic would read the forwarded ones as slot counts.
struct AbortOnUnwind;

impl Drop for AbortOnUnwind {
    fn drop(&mut self) {
        eprintln!("sg-heap: panic during a collection, the heap is unusable");
        std::process::abort();
    }
}

/// One scavenge.
struct Scavenge<'a, W: Word> {
    heap: &'a Heap<W>,
    from: &'a Space,
    to: &'a mut Space,
    /// Promoted objects whose slots are not forwarded yet.
    promoted: Vec<u64>,
    copied_bytes: u64,
    promoted_bytes: u64,
}

impl<W: Word> Scavenge<'_, W> {
    /// `value`, pointing at the object's new place if the object was in the nursery. Moves it on first sight.
    fn forward(&mut self, value: W) -> W {
        let Some(old) = value.addr() else { return value };
        if !self.from.contains(old) {
            return value;
        }
        // SAFETY: a pointer in a root or a live object's slot is to an object that was live when this scavenge
        // began, so `old` is its header or the forwarding word this scavenge wrote over it.
        let word = unsafe { space::read(old) };
        if word & FORWARDED != 0 {
            let new = word & !FORWARDED;
            // SAFETY: the forwarding word holds the address of the finished copy.
            return W::pointer(header_kind(unsafe { space::read(new) }), new);
        }
        let words = HEADER_WORDS + header_slots(word);
        let (new, header) = if word & AGED != 0 {
            let new = self.heap.old.borrow_mut().alloc(words).expect("memory to promote into");
            self.promoted.push(new);
            self.promoted_bytes += words as u64 * 8;
            (new, word & !AGED)
        } else {
            let new = self.to.bump(words).expect("survivors fit: both semispaces are the same size");
            self.copied_bytes += words as u64 * 8;
            (new, word | AGED)
        };
        // SAFETY: `old` is `words` words long, `new` is `words` fresh words in another space.
        unsafe {
            space::write(new, header);
            for i in 1..words as u64 {
                space::write(new + i * 8, space::read(old + i * 8));
            }
            space::write(old, new | FORWARDED);
        }
        W::pointer(header_kind(header), new)
    }

    /// Forwards every slot of a moved or old object. Returns the address after it, and whether it still points
    /// into the nursery.
    fn scan(&mut self, object: u64) -> (u64, bool) {
        // SAFETY: `object` is a copy this scavenge made or a remembered old object, so it starts with a header.
        let slots = header_slots(unsafe { space::read(object) });
        let end = object + (HEADER_WORDS + slots) as u64 * 8;
        let mut young = false;
        let mut slot = object + HEADER_WORDS as u64 * 8;
        while slot < end {
            // SAFETY: `slot` is inside the object, and slots always hold the bits of a `W`.
            let value = self.forward(W::from_bits(unsafe { space::read(slot) }));
            // SAFETY: as above; `forward` moved other objects, never the one being scanned.
            unsafe { space::write(slot, value.bits()) };
            young |= value.addr().is_some_and(|addr| self.to.contains(addr));
            slot += 8;
        }
        (end, young)
    }

    /// Scans an old object and sets its `REMEMBERED` bit to whether it still points into the nursery.
    fn scan_old(&mut self, object: u64) -> bool {
        let young = self.scan(object).1;
        // SAFETY: as in `scan`.
        unsafe {
            let header = space::read(object) & !REMEMBERED;
            space::write(object, if young { header | REMEMBERED } else { header });
        }
        young
    }
}
