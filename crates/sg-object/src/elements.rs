//! Elements: the properties whose key is an array index. They are stored by number, apart from the shape.

use crate::{Attributes, DefineError, Deleted, Found, Objects, KIND_OBJECT, KIND_STORE};
use sg_heap::{Local, OutOfMemory, Scope};
use sg_value::{Kind, Value};

/// A store this far past the end of the elements array makes the elements a dictionary instead of growing it.
pub const MAX_GAP: u32 = 1024;

/// What an object's elements are known to hold. It is in the object's header beside the shape id, and it only
/// ever moves down this list. Whatever the kind, an element is stored as a `Value`. "The length" here is
/// `Objects::elements_len`; an array's own length can be more, and there is nothing between the two.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ElementsKind {
    /// Every index below the length holds an int32.
    PackedInt = 0,
    HoleyInt = 1,
    /// Every index below the length holds a number: an int32 or a double.
    PackedDouble = 2,
    HoleyDouble = 3,
    /// Every index below the length holds a value.
    Packed = 4,
    Holey = 5,
    /// Indices in order with their attributes, for elements that are far apart or not plain data.
    Dictionary = 6,
}

impl ElementsKind {
    pub const fn from_bits(bits: u8) -> Option<Self> {
        Some(match bits {
            0 => Self::PackedInt,
            1 => Self::HoleyInt,
            2 => Self::PackedDouble,
            3 => Self::HoleyDouble,
            4 => Self::Packed,
            5 => Self::Holey,
            6 => Self::Dictionary,
            _ => return None,
        })
    }

    /// Whether an index below the length can be missing.
    pub const fn is_holey(self) -> bool {
        self as u8 & 1 == 1 || matches!(self, Self::Dictionary)
    }

    /// The kind of an array of this kind once `value` is in it, and with a hole if `hole`. Not for a dictionary.
    fn with(self, value: Value, hole: bool) -> Self {
        let needs = match value.kind() {
            Kind::Int32 => Self::PackedInt,
            Kind::Double => Self::PackedDouble,
            _ => Self::Packed,
        };
        let bits = (self as u8 & !1).max(needs as u8) | (self as u8 & 1) | u8::from(hole);
        Self::from_bits(bits).expect("an array's kind")
    }
}

/// The heap slot of an object that holds its elements: an array of values whose shape word is the length, or
/// for a dictionary an array of pairs whose shape word is how many there are.
const ELEMENTS: u32 = 1;
/// The elements kind is the byte above the shape id in the object's shape word.
const KIND_SHIFT: u32 = 32;
const KIND_BITS: u64 = 0xFF << KIND_SHIFT;
const HOLE: Value = Value::hole();

/// The first slot of a dictionary's pair: the index and the attributes as one number, so that pairs in the order
/// of their first slot are in the order of their index.
fn tag(index: u32, attributes: Attributes) -> Value {
    Value::from_f64((u64::from(index) * 16 + u64::from(attributes.bits())) as f64)
}

fn untag(tag: Value) -> (u32, Attributes) {
    let bits = tag.as_f64().expect("a dictionary's pair starts with a number") as u64;
    ((bits / 16) as u32, Attributes::from_bits((bits % 16) as u8))
}

/// An object's elements, as handles in the scope they were asked for in.
struct Elements<'s> {
    kind: ElementsKind,
    /// The array, or `undefined` if the object has none yet.
    store: Local<'s>,
    /// Elements below this index may be there; for a dictionary, how many pairs there are.
    len: u32,
    /// Slots in the array.
    slots: u32,
}

impl Objects {
    fn elements<'s>(&self, scope: &'s Scope<Value>, object: Local) -> Elements<'s> {
        assert_eq!(scope.kind(object), KIND_OBJECT, "not an object with a shape");
        let kind = ElementsKind::from_bits((scope.meta(object) >> KIND_SHIFT) as u8).expect("an elements kind");
        let store = scope.load(object, ELEMENTS);
        match scope.get(store).is_heap_pointer() {
            true => Elements { kind, store, len: scope.meta(store) as u32, slots: scope.slots(store) },
            false => Elements { kind, store, len: 0, slots: 0 },
        }
    }

    fn set_elements_kind(&self, scope: &Scope<Value>, object: Local, kind: ElementsKind) {
        scope.set_meta(object, scope.meta(object) & !KIND_BITS | (kind as u64) << KIND_SHIFT);
    }

    pub(crate) fn is_extensible(&self, scope: &Scope<Value>, object: Local) -> bool {
        self.shapes().is_extensible(self.shape(scope, object))
    }

    /// Whether a store may add an element: the object takes one, and the short way has no prototype to ask.
    fn adds_element(&self, scope: &Scope<Value>, object: Local, define: bool) -> bool {
        self.takes_element(scope, object) && (define || !self.prototype_elements.get())
    }

    /// Whether the object takes a new element. Asked just before one is added, so it is also where a prototype
    /// that gets an element is noticed.
    fn takes_element(&self, scope: &Scope<Value>, object: Local) -> bool {
        let (shapes, shape) = (self.shapes(), self.shape(scope, object));
        if shapes.prototype_record(shape).is_some() {
            self.prototype_elements.set(true);
        }
        shapes.is_extensible(shape)
    }

    pub fn elements_kind(&self, scope: &Scope<Value>, object: Local) -> ElementsKind {
        self.elements(&scope.child(), object).kind
    }

    /// One more than the highest index the object can have an element at.
    pub fn elements_len(&self, scope: &Scope<Value>, object: Local) -> u32 {
        let inner = scope.child();
        let elements = self.elements(&inner, object);
        match elements.kind {
            ElementsKind::Dictionary if elements.len == 0 => 0,
            ElementsKind::Dictionary => untag(inner.peek(elements.store, 2 * (elements.len - 1))).0 + 1,
            _ => elements.len,
        }
    }

    /// How many elements fit before the next store allocates.
    pub fn elements_capacity(&self, scope: &Scope<Value>, object: Local) -> u32 {
        let inner = scope.child();
        let elements = self.elements(&inner, object);
        match elements.kind {
            ElementsKind::Dictionary => elements.slots / 2,
            _ => elements.slots,
        }
    }

    /// Makes room for `capacity` elements at once, for a literal or a known length. Nothing for a dictionary.
    pub fn reserve_elements(&self, scope: &Scope<Value>, object: Local, capacity: u32) -> Result<(), OutOfMemory> {
        let inner = scope.child();
        let elements = self.elements(&inner, object);
        if elements.kind == ElementsKind::Dictionary || capacity <= elements.slots {
            return Ok(());
        }
        self.replace_elements(&inner, object, &elements, capacity, elements.len).map(drop)
    }

    /// Gives the object an array of `slots` slots that starts with the first `keep` slots of the one it has, and
    /// has the same shape word. If there is no memory the object keeps the array it has.
    fn replace_elements<'s>(
        &self,
        inner: &'s Scope<Value>,
        object: Local,
        elements: &Elements,
        slots: u32,
        keep: u32,
    ) -> Result<Local<'s>, OutOfMemory> {
        let (new, value) = (inner.alloc(KIND_STORE, slots)?, inner.immediate(Value::undefined()));
        for i in 0..keep {
            inner.load_into(value, elements.store, i);
            inner.store(new, i, value);
        }
        inner.set_meta(new, u64::from(elements.len));
        inner.store(object, ELEMENTS, new);
        Ok(new)
    }

    /// Where the pair for `index` is in a dictionary, or where it would go.
    fn search(&self, scope: &Scope<Value>, elements: &Elements, index: u32) -> Result<u32, u32> {
        let (mut low, mut high) = (0, elements.len);
        while low < high {
            let middle = low + (high - low) / 2;
            match untag(scope.peek(elements.store, 2 * middle)).0.cmp(&index) {
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
                std::cmp::Ordering::Equal => return Ok(middle),
            }
        }
        Err(low)
    }

    /// The object's own element. A hole, or an index past the end, is `Absent`: the caller goes up the prototypes.
    pub fn get_index<'s>(&self, scope: &'s Scope<Value>, object: Local, index: u32) -> Found<'s> {
        match self.get_own_index(scope, object, index) {
            Some((pair, attributes)) if attributes.contains(Attributes::ACCESSOR) => Found::Accessor(pair),
            Some((value, _)) => Found::Data(value),
            None => Found::Absent,
        }
    }

    pub fn get_own_index<'s>(
        &self,
        scope: &'s Scope<Value>,
        object: Local,
        index: u32,
    ) -> Option<(Local<'s>, Attributes)> {
        let to = scope.immediate(Value::undefined());
        let inner = scope.child();
        let elements = self.elements(&inner, object);
        if elements.kind == ElementsKind::Dictionary {
            let at = self.search(&inner, &elements, index).ok()?;
            inner.load_into(to, elements.store, 2 * at + 1);
            return Some((to, untag(inner.peek(elements.store, 2 * at)).1));
        }
        if index >= elements.len || inner.peek(elements.store, index) == HOLE {
            return None;
        }
        inner.load_into(to, elements.store, index);
        Some((to, Attributes::DATA))
    }

    /// The store of `object[index] = value` when nothing is in its way. `false`, and nothing has changed, when
    /// the elements are a dictionary or the store would make them one, or the index is new and the object takes
    /// no new keys: the caller then does it the long way, with `get_own_index` and `define_index`. It does not
    /// look at the prototypes: once one of them has an element (`any_prototype_has_elements`), a new index is
    /// also left to the long way, which is then `set`. So `true` is the whole of the assignment. Allocates only
    /// when the array must grow.
    pub fn set_index(
        &self,
        scope: &Scope<Value>,
        object: Local,
        index: u32,
        value: Local,
    ) -> Result<bool, OutOfMemory> {
        self.put_index(scope, object, index, value, false)
    }

    /// `set_index`; with `define`, without the look at whether a prototype has elements.
    fn put_index(
        &self,
        scope: &Scope<Value>,
        object: Local,
        index: u32,
        value: Local,
        define: bool,
    ) -> Result<bool, OutOfMemory> {
        assert!(index != u32::MAX, "2^32 - 1 is not an array index");
        let stored = scope.get(value);
        assert!(stored != HOLE, "the hole is not a value");
        let inner = scope.child();
        let elements = self.elements(&inner, object);
        if elements.kind == ElementsKind::Dictionary {
            return Ok(false);
        }
        if index < elements.len {
            // A hole that is filled is a new element; anything else is a write to one that is there.
            if inner.peek(elements.store, index) == HOLE && !self.adds_element(&inner, object, define) {
                return Ok(false);
            }
            inner.store(elements.store, index, value);
            self.set_elements_kind(&inner, object, elements.kind.with(stored, false));
            return Ok(true);
        }
        if !self.adds_element(&inner, object, define) || index - elements.slots.min(index) >= MAX_GAP {
            return Ok(false);
        }
        let store = match index < elements.slots {
            true => elements.store,
            false => {
                let needed = index + 1;
                let slots = needed.saturating_add(needed / 2 + 16);
                self.replace_elements(&inner, object, &elements, slots, elements.len)?
            }
        };
        // A slot past the length holds nothing that counts: the ones this store jumps over become holes now.
        (elements.len..index).for_each(|skipped| inner.store_immediate(store, skipped, HOLE));
        inner.store(store, index, value);
        inner.set_meta(store, u64::from(index) + 1);
        self.set_elements_kind(&inner, object, elements.kind.with(stored, index > elements.len));
        self.raise_length(&inner, object, index);
        Ok(true)
    }

    /// Adds an own element, or gives an existing one this value and these attributes; as `define_own`, it does not
    /// ask whether the old attributes allow that. Elements that are far apart, or not plain data, make the
    /// object's elements a dictionary for good. Panics for 2^32 - 1, which is not an array index.
    pub fn define_index(
        &self,
        scope: &Scope<Value>,
        object: Local,
        index: u32,
        attributes: Attributes,
        value: Local,
    ) -> Result<(), DefineError> {
        assert!(index != u32::MAX, "2^32 - 1 is not an array index");
        assert!(scope.get(value) != HOLE, "the hole is not a value");
        attributes.check();
        let oom = |_| DefineError::OutOfMemory;
        if self.elements_kind(scope, object) != ElementsKind::Dictionary {
            if attributes == Attributes::DATA && self.put_index(scope, object, index, value, true).map_err(oom)? {
                return Ok(());
            }
            if self.get_own_index(&scope.child(), object, index).is_none() && !self.takes_element(scope, object) {
                return Err(DefineError::NotExtensible);
            }
            self.elements_to_dictionary(scope, object).map_err(oom)?;
        }
        let inner = scope.child();
        let mut elements = self.elements(&inner, object);
        let at = match self.search(&inner, &elements, index) {
            Ok(at) => at,
            Err(_) if !self.takes_element(&inner, object) || !self.length_admits(&inner, object, index) => {
                return Err(DefineError::NotExtensible);
            }
            Err(at) => {
                if 2 * elements.len == elements.slots {
                    let pairs = elements.len + elements.len / 2 + 4;
                    elements.store =
                        self.replace_elements(&inner, object, &elements, 2 * pairs, elements.slots).map_err(oom)?;
                }
                // Every pair from here on moves up by one.
                let moved = inner.immediate(Value::undefined());
                for slot in (2 * at..2 * elements.len).rev() {
                    inner.load_into(moved, elements.store, slot);
                    inner.store(elements.store, slot + 2, moved);
                }
                inner.set_meta(elements.store, u64::from(elements.len) + 1);
                at
            }
        };
        inner.store_immediate(elements.store, 2 * at, tag(index, attributes));
        inner.store(elements.store, 2 * at + 1, value);
        self.raise_length(&inner, object, index);
        Ok(())
    }

    /// Makes the elements a dictionary with room for one more than it has. If there is no memory nothing changes.
    pub(crate) fn elements_to_dictionary(&self, scope: &Scope<Value>, object: Local) -> Result<(), OutOfMemory> {
        let inner = scope.child();
        let elements = self.elements(&inner, object);
        let present = |i: &u32| inner.peek(elements.store, *i) != HOLE;
        let count = (0..elements.len).filter(present).count() as u32;
        let (new, value) = (inner.alloc(KIND_STORE, 2 * (count + count / 2 + 4))?, inner.immediate(Value::undefined()));
        for (at, i) in (0..elements.len).filter(present).enumerate() {
            inner.load_into(value, elements.store, i);
            inner.store_immediate(new, 2 * at as u32, tag(i, Attributes::DATA));
            inner.store(new, 2 * at as u32 + 1, value);
        }
        inner.set_meta(new, u64::from(count));
        inner.store(object, ELEMENTS, new);
        self.set_elements_kind(&inner, object, ElementsKind::Dictionary);
        Ok(())
    }

    /// Removes an own element and lets go of its value. Never allocates. In an array it leaves a hole, also at
    /// the end: the length stays.
    pub fn delete_index(&self, scope: &Scope<Value>, object: Local, index: u32) -> Deleted {
        let inner = scope.child();
        let elements = self.elements(&inner, object);
        if elements.kind == ElementsKind::Dictionary {
            let Ok(at) = self.search(&inner, &elements, index) else { return Deleted::Absent };
            // Every pair after it moves down by one, and the last place is emptied.
            let moved = inner.immediate(Value::undefined());
            for slot in 2 * at + 2..2 * elements.len {
                inner.load_into(moved, elements.store, slot);
                inner.store(elements.store, slot - 2, moved);
            }
            for slot in [2 * elements.len - 2, 2 * elements.len - 1] {
                inner.store_immediate(elements.store, slot, Value::undefined());
            }
            inner.set_meta(elements.store, u64::from(elements.len) - 1);
            return Deleted::Removed;
        }
        if index >= elements.len || inner.peek(elements.store, index) == HOLE {
            return Deleted::Absent;
        }
        inner.store_immediate(elements.store, index, HOLE);
        let holey = ElementsKind::from_bits(elements.kind as u8 | 1).expect("an array's kind");
        self.set_elements_kind(&inner, object, holey);
        Deleted::Removed
    }

    /// Removes every element at `length` and above, highest first, and lets go of their values. It stops at one
    /// that is not configurable. Answers `length`, or one past the element it stopped at. Never allocates.
    pub(crate) fn cut_elements(&self, scope: &Scope<Value>, object: Local, length: u32) -> u32 {
        let inner = scope.child();
        let elements = self.elements(&inner, object);
        if elements.kind != ElementsKind::Dictionary {
            // Every element of an array can be deleted. The kind stays: it never says less than is true.
            if length < elements.len {
                (length..elements.len).for_each(|gone| inner.store_immediate(elements.store, gone, Value::undefined()));
                inner.set_meta(elements.store, u64::from(length));
            }
            return length;
        }
        let (mut count, mut reached) = (elements.len, length);
        while count > 0 {
            let (index, attributes) = untag(inner.peek(elements.store, 2 * count - 2));
            if index < length {
                break;
            }
            if !attributes.contains(Attributes::CONFIGURABLE) {
                reached = index + 1;
                break;
            }
            for slot in [2 * count - 2, 2 * count - 1] {
                inner.store_immediate(elements.store, slot, Value::undefined());
            }
            count -= 1;
        }
        inner.set_meta(elements.store, u64::from(count));
        reached
    }

    /// Makes every element what `Attributes::restricted` says. Elements that are not a dictionary are left: the
    /// caller made them one if there were any.
    pub(crate) fn restrict_elements(&self, scope: &Scope<Value>, object: Local, frozen: bool) {
        let inner = scope.child();
        let elements = self.elements(&inner, object);
        if elements.kind == ElementsKind::Dictionary {
            for at in 0..elements.len {
                let (index, attributes) = untag(inner.peek(elements.store, 2 * at));
                inner.store_immediate(elements.store, 2 * at, tag(index, attributes.restricted(frozen)));
            }
        }
    }

    /// Whether every element's attributes pass `test`. Allocates nothing.
    pub(crate) fn all_elements(&self, scope: &Scope<Value>, object: Local, test: impl Fn(Attributes) -> bool) -> bool {
        let inner = scope.child();
        let elements = self.elements(&inner, object);
        match elements.kind {
            ElementsKind::Dictionary => (0..elements.len).all(|at| test(untag(inner.peek(elements.store, 2 * at)).1)),
            // Every element of an array is plain data.
            _ => test(Attributes::DATA) || (0..elements.len).all(|i| inner.peek(elements.store, i) == HOLE),
        }
    }

    /// The indices that have an element, lowest first. In the order of an object's own keys they come before
    /// `own_keys`.
    pub fn own_indices(&self, scope: &Scope<Value>, object: Local) -> Vec<(u32, Attributes)> {
        let inner = scope.child();
        let elements = self.elements(&inner, object);
        match elements.kind {
            ElementsKind::Dictionary => {
                (0..elements.len).map(|at| untag(inner.peek(elements.store, 2 * at))).collect()
            }
            _ => (0..elements.len)
                .filter(|&i| inner.peek(elements.store, i) != HOLE)
                .map(|i| (i, Attributes::DATA))
                .collect(),
        }
    }
}
