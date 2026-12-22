use crate::PropertyKey;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::num::NonZeroU32;
use std::rc::Rc;

/// The most keys a shape can have; an object with more is a dictionary.
pub const MAX_PROPERTIES: u32 = 1024;

/// Steps that are not additions (new attributes, another prototype, no more keys, sealing) that a shape can be
/// away from its root. The next such step answers with a dictionary.
pub const MAX_CHANGES: u32 = 32;

/// One shape of one `ShapeTable`. An id is used again only after `ShapeTable::sweep` has reported it dead. Two objects
/// with one id have the same keys, slots, attributes, prototype and class, unless the id is a dictionary's
/// (`ShapeTable::is_dictionary`), which belongs to one object and changes with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShapeId(NonZeroU32);

impl ShapeId {
    /// For the object's header.
    pub const fn to_bits(self) -> u32 {
        self.0.get()
    }

    /// From an object's header; `None` for 0, which no shape has. The id is only as good as where it came from.
    pub const fn from_bits(bits: u32) -> Option<Self> {
        match NonZeroU32::new(bits) {
            Some(bits) => Some(ShapeId(bits)),
            None => None,
        }
    }

    fn at(self) -> usize {
        self.0.get() as usize - 1
    }
}

/// A prototype object, by its number in the table of prototypes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProtoId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Attributes(u8);

impl Attributes {
    pub const WRITABLE: Attributes = Attributes(1);
    pub const ENUMERABLE: Attributes = Attributes(2);
    pub const CONFIGURABLE: Attributes = Attributes(4);
    /// The slot holds a getter and setter pair, not the value.
    pub const ACCESSOR: Attributes = Attributes(8);
    /// What an assignment or an object literal makes.
    pub const DATA: Attributes = Attributes(7);

    /// The four flags as a number below 16.
    pub(crate) const fn bits(self) -> u8 {
        self.0
    }

    pub(crate) const fn from_bits(bits: u8) -> Attributes {
        Attributes(bits & 15)
    }

    pub const fn contains(self, other: Attributes) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn with(self, other: Attributes) -> Attributes {
        Attributes(self.0 | other.0)
    }

    /// These attributes on a sealed object, or with `frozen` on a frozen one: not configurable, and a frozen
    /// value is not writable either. An accessor never was (`check`), and its setter still runs.
    pub(crate) const fn restricted(self, frozen: bool) -> Attributes {
        let fixed = self.without(Attributes::CONFIGURABLE);
        if frozen {
            return fixed.without(Attributes::WRITABLE);
        }
        fixed
    }

    /// Panics for attributes no property has: `WRITABLE` says whether a value can be written, and an accessor
    /// has none, so the two never go together and `WRITABLE` alone tells a store what it needs to know.
    pub(crate) fn check(self) {
        let both = Attributes::ACCESSOR.with(Attributes::WRITABLE);
        assert!(!self.contains(both), "an accessor is not writable");
    }

    pub const fn without(self, other: Attributes) -> Attributes {
        Attributes(self.0 & !other.0)
    }
}

/// Where a value is: in the object, or in the array its later properties go to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SlotIndex(u32);

impl SlotIndex {
    const OVERFLOW: u32 = 1 << 31;

    pub const fn inline(slot: u8) -> Self {
        SlotIndex(slot as u32)
    }

    pub const fn overflow(slot: u32) -> Self {
        SlotIndex(Self::OVERFLOW | slot)
    }

    pub const fn as_inline(self) -> Option<u8> {
        if self.0 & Self::OVERFLOW == 0 {
            Some(self.0 as u8)
        } else {
            None
        }
    }

    pub const fn as_overflow(self) -> Option<u32> {
        if self.0 & Self::OVERFLOW != 0 {
            Some(self.0 & !Self::OVERFLOW)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Property {
    pub slot: SlotIndex,
    pub attributes: Attributes,
}

/// What `ShapeTable::add` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Added {
    pub to: ShapeId,
    pub slot: SlotIndex,
    /// The overflow array must grow to `ShapeTable::overflow_capacity(to)` before the value is stored.
    pub grows: bool,
}

/// What an object has before its first property.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Root {
    pub proto: Option<ProtoId>,
    /// What sort of object it is (ordinary, array, function, ...); the meaning is the caller's.
    pub class: u8,
    /// How many slots the object itself has for values.
    pub inline_slots: u8,
    /// How many of those, the first ones, are the object's own and never hold a property: a function's code and
    /// environment, say. They are read and written with `Objects::load` and `store` and `SlotIndex::inline`.
    pub reserved: u8,
}

/// Keys are small numbers, so a multiplication is hash enough, but not alone: a product's low bits come from the
/// key's low bits only, a table picks its bucket by them, and a page can steer which numbers its strings get.
/// `finish` therefore folds the high bits down.
#[derive(Default)]
struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }
    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|&byte| self.write_u64(u64::from(byte)));
    }
    fn write_u8(&mut self, n: u8) {
        self.write_u64(u64::from(n));
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(26) ^ n).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
    fn write_isize(&mut self, n: isize) {
        self.write_u64(n as u64);
    }
}

type Map<K, V> = HashMap<K, V, BuildHasherDefault<KeyHasher>>;

/// Up to this many keys are searched one by one.
const LINEAR: usize = 8;

/// The keys of a line of shapes, oldest first: each shape in the line has the first `count` of them. A key's place
/// here is also its slot.
///
/// A key is in a list at most once. That is what lets `places` hold one place for a key, and it holds because a
/// list is only added to by the shape whose keys are all of it (`Shape::keys_with`), with a key that shape does
/// not have (`ShapeTable::add`). A sweep cuts off the keys that only dead shapes had.
#[derive(Clone, Default)]
struct Keys {
    list: Vec<(PropertyKey, Attributes)>,
    /// Every key's place, once there are more than `LINEAR`.
    places: Map<PropertyKey, u32>,
}

impl Keys {
    fn first(&self, count: u32) -> Keys {
        let mut keys = Keys::default();
        self.list[..count as usize].iter().for_each(|&(key, attributes)| keys.push(key, attributes));
        keys
    }

    fn push(&mut self, key: PropertyKey, attributes: Attributes) {
        debug_assert!(self.find(key, self.list.len() as u32).is_none(), "a key is in a list once");
        self.list.push((key, attributes));
        if self.list.len() == LINEAR + 1 {
            self.places = self.list.iter().zip(0..).map(|(entry, place)| (entry.0, place)).collect();
        } else if self.list.len() > LINEAR {
            self.places.insert(key, self.list.len() as u32 - 1);
        }
    }

    /// Forgets the keys after the first `count`, and gives their memory back.
    fn truncate(&mut self, count: u32) {
        if (count as usize) < self.list.len() {
            self.list.truncate(count as usize);
            self.list.shrink_to_fit();
            match self.list.len() > LINEAR {
                true => self.places.retain(|_, place| *place < count),
                false => self.places.clear(),
            }
            self.places.shrink_to_fit();
        }
    }

    /// The place of `key` among the first `count` keys.
    fn find(&self, key: PropertyKey, count: u32) -> Option<u32> {
        if self.list.len() > LINEAR {
            return self.places.get(&key).copied().filter(|&place| place < count);
        }
        self.list[..count as usize].iter().position(|entry| entry.0 == key).map(|place| place as u32)
    }
}

/// The keys of one dictionary. Unlike `Keys`, a key's place in the order is not its slot: a deleted key leaves the
/// others where they are, and its slot goes to the next key added.
#[derive(Default)]
struct Dictionary {
    /// In the order the keys were added, with their slots (counted as `Root::slot` counts places); `None` where a
    /// key was deleted.
    list: Vec<Option<(PropertyKey, Attributes, u32)>>,
    /// Every key's place in `list`.
    places: Map<PropertyKey, u32>,
    /// Slots that deleted keys gave back.
    free: Vec<u32>,
    /// Slots ever handed out; the object's storage is at least this long.
    slots: u32,
    /// The object's number, if it is a prototype.
    record: Option<ProtoId>,
}

impl Dictionary {
    fn entries(&self) -> impl Iterator<Item = (PropertyKey, Attributes, u32)> + '_ {
        self.list.iter().flatten().copied()
    }

    fn find(&self, key: PropertyKey) -> Option<(Attributes, u32)> {
        let &place = self.places.get(&key)?;
        self.list[place as usize].map(|(_, attributes, slot)| (attributes, slot))
    }

    fn push(&mut self, key: PropertyKey, attributes: Attributes) -> u32 {
        let slot = self.free.pop().unwrap_or_else(|| {
            self.slots += 1;
            self.slots - 1
        });
        self.places.insert(key, self.list.len() as u32);
        self.list.push(Some((key, attributes, slot)));
        slot
    }

    fn remove(&mut self, key: PropertyKey) {
        let place = self.places.remove(&key).expect("the shape has this key") as usize;
        let (_, _, slot) = self.list[place].take().expect("a key that is listed");
        self.free.push(slot);
        // Deleted keys are squeezed out once they are half the list, so the list is never more than twice the keys.
        if self.places.len() * 2 < self.list.len() {
            self.list.retain(Option::is_some);
            self.places = self.entries().zip(0..).map(|(entry, place)| (entry.0, place)).collect();
        }
    }
}

/// How a shape was made from its parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Step {
    Add(PropertyKey, Attributes),
    Reconfigure(PropertyKey, Attributes),
    SetProto(Option<ProtoId>),
    PreventExtensions,
    /// Every key at once, so that sealing an object with many keys is one shape and not one for each key.
    Seal,
    Freeze,
}

struct Shape {
    root: Root,
    extensible: bool,
    count: u32,
    keys: Rc<RefCell<Keys>>,
    /// How many steps that are not additions lead here from the root; at most `MAX_CHANGES`.
    changes: u32,
    /// `None` for a root shape and for a dictionary.
    made: Option<(ShapeId, Step)>,
    children: Map<Step, ShapeId>,
    /// The keys, if this is a dictionary; `keys` is not used then, and `count` is how many keys it has.
    dictionary: Option<Dictionary>,
}

/// Every shape of one realm's heap.
#[derive(Default)]
pub struct ShapeTable {
    shapes: Vec<Option<Shape>>,
    free: Vec<ShapeId>,
    roots: Map<Root, ShapeId>,
}

impl ShapeTable {
    pub fn new() -> Self {
        ShapeTable::default()
    }

    /// Shapes in use.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.shapes.len() - self.free.len()
    }

    fn get(&self, id: ShapeId) -> &Shape {
        self.shapes[id.at()].as_ref().expect("a shape that was swept")
    }

    fn insert(&mut self, shape: Shape) -> ShapeId {
        if let Some(id) = self.free.pop() {
            self.shapes[id.at()] = Some(shape);
            return id;
        }
        self.shapes.push(Some(shape));
        let id = u32::try_from(self.shapes.len()).ok().and_then(NonZeroU32::new);
        ShapeId(id.expect("fewer than 2^32 shapes"))
    }

    /// The shape of a new object with no properties.
    pub fn root(&mut self, root: Root) -> ShapeId {
        assert!(root.reserved <= root.inline_slots, "reserved slots are among the object's own");
        if let Some(&id) = self.roots.get(&root) {
            return id;
        }
        let id = self.insert(Shape {
            root,
            extensible: true,
            count: 0,
            keys: Rc::default(),
            changes: 0,
            made: None,
            children: Map::default(),
            dictionary: None,
        });
        self.roots.insert(root, id);
        id
    }

    /// The shape `step` leads to, made with `make` the first time.
    fn child(&mut self, from: ShapeId, step: Step, make: impl FnOnce(&Shape) -> Shape) -> ShapeId {
        if let Some(&id) = self.get(from).children.get(&step) {
            return id;
        }
        let parent = self.get(from);
        let changes = parent.changes + u32::from(!matches!(step, Step::Add(..)));
        debug_assert!(changes <= MAX_CHANGES, "a spent shape takes no more changes");
        let shape = Shape { made: Some((from, step)), changes, children: Map::default(), ..make(parent) };
        let id = self.insert(shape);
        self.shapes[from.at()].as_mut().expect("just read").children.insert(step, id);
        id
    }

    pub fn proto(&self, id: ShapeId) -> Option<ProtoId> {
        self.get(id).root.proto
    }

    pub fn class(&self, id: ShapeId) -> u8 {
        self.get(id).root.class
    }

    /// The slot of the first property an object with this shape got.
    pub(crate) fn first_slot(&self, id: ShapeId) -> SlotIndex {
        self.get(id).root.slot(0)
    }

    pub fn is_extensible(&self, id: ShapeId) -> bool {
        self.get(id).extensible
    }

    pub fn property_count(&self, id: ShapeId) -> u32 {
        self.get(id).count
    }

    /// How long the overflow array of an object with this shape is at least: 0, 4, 8, 16, ... For a dictionary it
    /// never gets shorter.
    pub fn overflow_capacity(&self, id: ShapeId) -> u32 {
        let shape = self.get(id);
        shape.root.overflow_capacity(shape.dictionary.as_ref().map_or(shape.count, |dictionary| dictionary.slots))
    }

    pub fn lookup(&self, id: ShapeId, key: PropertyKey) -> Option<Property> {
        let shape = self.get(id);
        if let Some(dictionary) = &shape.dictionary {
            let (attributes, slot) = dictionary.find(key)?;
            return Some(Property { slot: shape.root.slot(slot), attributes });
        }
        let keys = shape.keys.borrow();
        let place = keys.find(key, shape.count)?;
        Some(Property { slot: shape.root.slot(place), attributes: keys.list[place as usize].1 })
    }

    /// The properties in the order they were added, names and symbols together. Script wants the names first
    /// and then the symbols: `Objects::own_property_keys` splits them.
    pub fn properties(&self, id: ShapeId) -> impl Iterator<Item = (PropertyKey, Property)> + '_ {
        let shape = self.get(id);
        let keys = shape.keys.borrow();
        let listed: Vec<(PropertyKey, Attributes, u32)> = match &shape.dictionary {
            Some(dictionary) => dictionary.entries().collect(),
            None => {
                let listed = keys.list[..shape.count as usize].iter().zip(0..);
                listed.map(|(&(key, attributes), place)| (key, attributes, place)).collect()
            }
        };
        let root = shape.root;
        listed.into_iter().map(move |(key, attributes, slot)| (key, Property { slot: root.slot(slot), attributes }))
    }

    /// A dictionary of the shape's own if the shape has had all the changes a shape may have: the change the
    /// caller is about to make is then made there, in place. Without this, one object that changes an attribute
    /// or its prototype back and forth gets a new shape each time, and a sweep frees none of them, because each
    /// is an ancestor of the one that is live.
    fn spent(&mut self, id: ShapeId) -> Option<ShapeId> {
        (self.get(id).changes == MAX_CHANGES).then(|| self.to_dictionary(id))
    }

    /// The shape and its dictionary, to change in place; `None` if it is not one.
    fn dictionary(&mut self, id: ShapeId) -> Option<(&mut Shape, Dictionary)> {
        let shape = self.shapes[id.at()].as_mut().expect("a shape that was swept");
        let dictionary = shape.dictionary.take()?;
        Some((shape, dictionary))
    }

    /// The shape after adding `key`. `None` when there are too many for a shape: the object must become a
    /// dictionary, which takes any number. Panics if the shape has the key or is not extensible, or if the key is
    /// an array index.
    pub fn add(&mut self, id: ShapeId, key: PropertyKey, attributes: Attributes) -> Option<Added> {
        assert!(key.as_index().is_none(), "an array index is an element");
        attributes.check();
        let shape = self.get(id);
        assert!(shape.extensible, "the shape is not extensible");
        let (root, count) = (shape.root, shape.count);
        let in_dictionary = shape.dictionary.as_ref().is_some_and(|dictionary| dictionary.find(key).is_some());
        assert!(!in_dictionary, "the shape has this key");
        if let Some((shape, mut dictionary)) = self.dictionary(id) {
            let before = root.overflow_capacity(dictionary.slots);
            let slot = root.slot(dictionary.push(key, attributes));
            let grows = root.overflow_capacity(dictionary.slots) != before;
            (shape.count, shape.dictionary) = (count + 1, Some(dictionary));
            return Some(Added { to: id, slot, grows });
        }
        if count == MAX_PROPERTIES {
            return None;
        }
        let to = self.child(id, Step::Add(key, attributes), |parent| {
            // Looked up only when the step is new: a step that is there was checked when it was made, and
            // following one is what an object literal does every time it runs.
            assert!(parent.keys.borrow().find(key, parent.count).is_none(), "the shape has this key");
            Shape { count: count + 1, keys: parent.keys_with(key, attributes), ..parent.copy() }
        });
        let grows = root.overflow_capacity(count) != root.overflow_capacity(count + 1);
        Some(Added { to, slot: root.slot(count), grows })
    }

    /// The shape after changing the attributes of `key`, which keeps its slot. Panics if the shape lacks it.
    pub fn reconfigure(&mut self, id: ShapeId, key: PropertyKey, attributes: Attributes) -> ShapeId {
        attributes.check();
        if let Some((shape, mut dictionary)) = self.dictionary(id) {
            let place = *dictionary.places.get(&key).expect("the shape has this key") as usize;
            dictionary.list[place].as_mut().expect("a key that is listed").1 = attributes;
            shape.dictionary = Some(dictionary);
            return id;
        }
        let shape = self.get(id);
        let place = shape.keys.borrow().find(key, shape.count).expect("the shape has this key") as usize;
        if shape.keys.borrow().list[place].1 == attributes {
            return id;
        }
        if let Some(own) = self.spent(id) {
            return self.reconfigure(own, key, attributes);
        }
        self.child(id, Step::Reconfigure(key, attributes), |parent| {
            let mut keys = parent.keys.borrow().first(parent.count);
            keys.list[place].1 = attributes;
            Shape { keys: Rc::new(RefCell::new(keys)), ..parent.copy() }
        })
    }

    pub fn set_proto(&mut self, id: ShapeId, proto: Option<ProtoId>) -> ShapeId {
        if self.proto(id) == proto {
            return id;
        }
        if let Some((shape, dictionary)) = self.dictionary(id) {
            (shape.root.proto, shape.dictionary) = (proto, Some(dictionary));
            return id;
        }
        if let Some(own) = self.spent(id) {
            return self.set_proto(own, proto);
        }
        self.child(id, Step::SetProto(proto), |parent| Shape {
            root: Root { proto, ..parent.root },
            ..parent.copy()
        })
    }

    pub fn prevent_extensions(&mut self, id: ShapeId) -> ShapeId {
        if !self.is_extensible(id) {
            return id;
        }
        if let Some((shape, dictionary)) = self.dictionary(id) {
            (shape.extensible, shape.dictionary) = (false, Some(dictionary));
            return id;
        }
        if let Some(own) = self.spent(id) {
            return self.prevent_extensions(own);
        }
        self.child(id, Step::PreventExtensions, |parent| Shape { extensible: false, ..parent.copy() })
    }

    /// Whether every property's attributes pass `test`.
    pub(crate) fn all_attributes(&self, id: ShapeId, test: impl Fn(Attributes) -> bool) -> bool {
        let shape = self.get(id);
        match &shape.dictionary {
            Some(dictionary) => dictionary.entries().all(|(_, attributes, _)| test(attributes)),
            None => shape.keys.borrow().list[..shape.count as usize].iter().all(|&(_, attributes)| test(attributes)),
        }
    }

    /// Whether this is the shape of a sealed object, or with `frozen` of a frozen one: it takes no keys and
    /// every property is as `set_integrity` would leave it. An object's elements are not the shape's to know.
    pub fn has_integrity(&self, id: ShapeId, frozen: bool) -> bool {
        !self.is_extensible(id) && self.all_attributes(id, |attributes| attributes.restricted(frozen) == attributes)
    }

    /// The shape after `Object.seal`, or with `frozen` after `Object.freeze`: it takes no keys, no property is
    /// configurable, and for `frozen` no value is writable. Every property keeps its slot. This is one step
    /// whatever the number of keys, and every object of the shape takes the same one.
    pub fn set_integrity(&mut self, id: ShapeId, frozen: bool) -> ShapeId {
        if let Some((shape, mut dictionary)) = self.dictionary(id) {
            dictionary.list.iter_mut().flatten().for_each(|entry| entry.1 = entry.1.restricted(frozen));
            (shape.extensible, shape.dictionary) = (false, Some(dictionary));
            return id;
        }
        if self.has_integrity(id, frozen) {
            return id;
        }
        if let Some(own) = self.spent(id) {
            return self.set_integrity(own, frozen);
        }
        let step = if frozen { Step::Freeze } else { Step::Seal };
        self.child(id, step, |parent| {
            let mut keys = parent.keys.borrow().first(parent.count);
            keys.list.iter_mut().for_each(|entry| entry.1 = entry.1.restricted(frozen));
            Shape { extensible: false, keys: Rc::new(RefCell::new(keys)), ..parent.copy() }
        })
    }

    /// A dictionary with this shape's properties, for one object alone. The four steps that are not additions
    /// make one themselves when the shape has had `MAX_CHANGES` of them, so the shape any of them answers with
    /// goes to the one object the caller is changing and to no other. A dictionary changes in place: `add`,
    /// `reconfigure`, `set_proto`, `prevent_extensions`, `set_integrity` and `remove` all answer with the id they were
    /// given. So its
    /// id says nothing about its keys, and a cache must never remember one. Deleting a key leaves the other keys'
    /// slots alone; a later key takes the free slot. A dictionary of a dictionary is itself.
    pub fn to_dictionary(&mut self, id: ShapeId) -> ShapeId {
        let shape = self.get(id);
        if shape.dictionary.is_some() {
            return id;
        }
        let mut dictionary = Dictionary::default();
        // Each key keeps the slot it has, so the object's values stay where they are.
        for &(key, attributes) in &shape.keys.borrow().list[..shape.count as usize] {
            dictionary.push(key, attributes);
        }
        let copy = Shape { keys: Rc::default(), dictionary: Some(dictionary), ..shape.copy() };
        self.insert(copy)
    }

    pub fn is_dictionary(&self, id: ShapeId) -> bool {
        self.get(id).dictionary.is_some()
    }

    /// The number, as a prototype, of the object that owns this dictionary.
    pub fn prototype_record(&self, id: ShapeId) -> Option<ProtoId> {
        self.get(id).dictionary.as_ref()?.record
    }

    /// Says that the object that owns this dictionary is prototype number `record`. Panics if it is not one.
    pub fn set_prototype_record(&mut self, id: ShapeId, record: ProtoId) {
        let (shape, mut dictionary) = self.dictionary(id).expect("a prototype has a dictionary");
        dictionary.record = Some(record);
        shape.dictionary = Some(dictionary);
    }

    /// The shape after deleting `key`, if adding it was the shape's last step; otherwise `None`, and the object must
    /// become a dictionary, where any key can be deleted. Panics if the shape lacks the key.
    pub fn remove(&mut self, id: ShapeId, key: PropertyKey) -> Option<ShapeId> {
        assert!(self.lookup(id, key).is_some(), "the shape has this key");
        if let Some((shape, mut dictionary)) = self.dictionary(id) {
            dictionary.remove(key);
            (shape.count, shape.dictionary) = (shape.count - 1, Some(dictionary));
            return Some(id);
        }
        match self.get(id).made {
            Some((parent, Step::Add(added, _))) if added == key => Some(parent),
            _ => None,
        }
    }

    /// Frees every shape that `is_live` does not name and that no live shape was made from, and returns their ids.
    /// Whoever remembers one of these must forget it before the next shape is made: the ids will be used again.
    pub fn sweep(&mut self, is_live: impl Fn(ShapeId) -> bool) -> Vec<ShapeId> {
        let mut keep = vec![false; self.shapes.len()];
        let ids = (1..=self.shapes.len() as u32).map(|n| ShapeId(NonZeroU32::new(n).expect("from 1")));
        let used: Vec<ShapeId> = ids.filter(|id| self.shapes[id.at()].is_some()).collect();
        for &id in used.iter().filter(|&&id| is_live(id)) {
            let mut next = Some(id);
            while let Some(id) = next.filter(|id| !keep[id.at()]) {
                keep[id.at()] = true;
                next = self.get(id).made.map(|made| made.0);
            }
        }
        let dead: Vec<ShapeId> = used.into_iter().filter(|id| !keep[id.at()]).collect();
        for &id in &dead {
            let shape = self.shapes[id.at()].take().expect("it was in use");
            match shape.made {
                // A dictionary has no parent either, and may have the description of a root that is in use.
                None if self.roots.get(&shape.root) == Some(&id) => _ = self.roots.remove(&shape.root),
                None => {}
                Some((parent, step)) => {
                    if let Some(parent) = &mut self.shapes[parent.at()] {
                        parent.children.remove(&step);
                    }
                }
            }
        }
        self.free.extend(&dead);
        // A list keeps the keys a live shape has. The ones after them were added by shapes that are gone.
        let mut longest: HashMap<*const RefCell<Keys>, u32> = HashMap::new();
        for shape in self.shapes.iter().flatten() {
            let count = longest.entry(Rc::as_ptr(&shape.keys)).or_default();
            *count = (*count).max(shape.count);
        }
        for shape in self.shapes.iter().flatten() {
            shape.keys.borrow_mut().truncate(longest[&Rc::as_ptr(&shape.keys)]);
        }
        dead
    }
}

impl Root {
    fn slot(self, place: u32) -> SlotIndex {
        let place = place + u32::from(self.reserved);
        match place.checked_sub(u32::from(self.inline_slots)) {
            None => SlotIndex::inline(place as u8),
            Some(place) => SlotIndex::overflow(place),
        }
    }

    fn overflow_capacity(self, count: u32) -> u32 {
        match (count + u32::from(self.reserved)).saturating_sub(u32::from(self.inline_slots)) {
            0 => 0,
            overflow => overflow.next_power_of_two().max(4),
        }
    }
}

impl Shape {
    /// The same object description, with no place in the tree yet.
    fn copy(&self) -> Shape {
        Shape {
            root: self.root,
            extensible: self.extensible,
            count: self.count,
            changes: self.changes,
            keys: Rc::clone(&self.keys),
            made: None,
            children: Map::default(),
            dictionary: None,
        }
    }

    /// This shape's keys and one more: in the same list if nothing follows this shape's keys there, else in a copy.
    fn keys_with(&self, key: PropertyKey, attributes: Attributes) -> Rc<RefCell<Keys>> {
        if self.keys.borrow().list.len() == self.count as usize {
            self.keys.borrow_mut().push(key, attributes);
            return Rc::clone(&self.keys);
        }
        let mut keys = self.keys.borrow().first(self.count);
        keys.push(key, attributes);
        Rc::new(RefCell::new(keys))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::hash::BuildHasher;

    const PLAIN: Root = Root { proto: None, class: 0, inline_slots: 4, reserved: 0 };

    /// A page can give its strings numbers that share their low bits, by interning others in between. A table
    /// picks the bucket from the low bits of the hash.
    #[test]
    fn keys_that_share_their_low_bits_do_not_share_a_bucket() {
        let build = BuildHasherDefault::<KeyHasher>::default();
        for shift in [8, 16, 22] {
            let keys = (0..1024u32).map(|i| PropertyKey::string(i << shift));
            let buckets: HashSet<u64> = keys.clone().map(|key| build.hash_one(key) & 1023).collect();
            assert!(buckets.len() > 500, "{} of 1,024 buckets for multiples of 2^{shift}", buckets.len());
            let steps = keys.map(|key| Step::Add(key, Attributes::DATA));
            let buckets: HashSet<u64> = steps.map(|step| build.hash_one(step) & 1023).collect();
            assert!(buckets.len() > 500, "{} of 1,024 buckets for steps, 2^{shift}", buckets.len());
        }
    }

    #[test]
    fn a_sweep_cuts_the_keys_of_dead_shapes_off_a_shared_list() {
        let mut table = ShapeTable::new();
        let key = PropertyKey::string;
        let mut line = vec![table.root(PLAIN)];
        for k in 0..20 {
            line.push(table.add(line[k as usize], key(k), Attributes::DATA).unwrap().to);
        }
        // How long a shape's list is, and how many keys its map has.
        let list = |table: &ShapeTable, id: ShapeId| {
            let keys = table.get(id).keys.borrow();
            (keys.list.len(), keys.places.len())
        };
        assert_eq!(list(&table, line[12]), (20, 20));
        // Only the shape with 12 keys is in use: the 8 keys after them go with the shapes that had them.
        assert_eq!(table.sweep(|id| id == line[12]).len(), 8);
        assert_eq!((list(&table, line[12]), list(&table, line[0])), ((12, 12), (12, 12)));
        assert_eq!(table.lookup(line[12], key(11)).map(|property| property.slot), Some(SlotIndex::overflow(7)));
        assert_eq!((table.lookup(line[12], key(12)), table.lookup(line[3], key(3))), (None, None));
        // The line goes on in the same list.
        let next = table.add(line[12], key(40), Attributes::DATA).unwrap().to;
        assert!(Rc::ptr_eq(&table.get(next).keys, &table.get(line[0]).keys));
        assert_eq!(list(&table, next), (13, 13));
        assert_eq!(table.lookup(next, key(40)).map(|property| property.slot), Some(SlotIndex::overflow(8)));
        // A list that is short enough to search one by one has no map, and gets one again when it is long.
        table.sweep(|id| id == line[5]);
        assert_eq!(list(&table, line[5]), (5, 0));
        assert!(table.lookup(line[5], key(4)).is_some() && table.lookup(line[5], key(5)).is_none());
        let mut id = line[5];
        for k in 50..60 {
            id = table.add(id, key(k), Attributes::DATA).unwrap().to;
        }
        assert_eq!(list(&table, id), (15, 15));
        assert!((0..5).chain(50..60).all(|k| table.lookup(id, key(k)).is_some()));
        assert!(table.lookup(id, key(5)).is_none() && table.lookup(id, key(40)).is_none());
    }

    /// Run by `cargo test -p sg-object`. A page can add and delete keys for ever; the list must not grow with it.
    #[test]
    fn a_dictionarys_list_is_never_more_than_twice_its_keys() {
        let mut dictionary = Dictionary::default();
        let key = PropertyKey::string;
        (0..10).for_each(|k| _ = dictionary.push(key(k), Attributes::DATA));
        for k in 10..10_000 {
            dictionary.remove(key(k - 10));
            dictionary.push(key(k), Attributes::DATA);
            assert!(dictionary.list.len() <= 21, "{} entries for 10 keys", dictionary.list.len());
        }
        let keys: Vec<_> = dictionary.entries().map(|entry| entry.0).collect();
        assert_eq!(keys, (9990..10_000).map(key).collect::<Vec<_>>());
        assert_eq!((dictionary.slots, dictionary.places.len()), (10, 10));
    }
}
