use crate::PropertyKey;
use std::cell::RefCell;
use std::collections::{hash_map, BTreeMap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};
use std::num::NonZeroU32;
use std::rc::Rc;

/// The most keys a shape can have; an object with more is a dictionary.
pub const MAX_PROPERTIES: u32 = 1024;
/// The most slots a dictionary numbers: what one heap object can hold.
const MAX_PLACES: u32 = 1 << 27;

/// One shape of one `ShapeTable`. An id is used again only after `ShapeTable::sweep` has reported it dead.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShapeId(NonZeroU32);

impl ShapeId {
    /// For the object's header.
    pub const fn to_bits(self) -> u32 {
        self.0.get()
    }

    /// The id a header holds; `None` for 0. Any other number names a shape only while that shape is in use.
    pub const fn from_bits(bits: u32) -> Option<ShapeId> {
        match NonZeroU32::new(bits) {
            Some(id) => Some(ShapeId(id)),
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

    pub const fn contains(self, other: Attributes) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn with(self, other: Attributes) -> Attributes {
        Attributes(self.0 | other.0)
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
    /// How many properties are stored in the object itself.
    pub inline_slots: u8,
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
    #[inline]
    fn find(&self, key: PropertyKey, count: u32) -> Option<u32> {
        // Descendants can extend the shared list well beyond this shape's prefix.
        if count as usize > LINEAR {
            return self.places.get(&key).copied().filter(|&place| place < count);
        }
        self.list[..count as usize].iter().position(|entry| entry.0 == key).map(|place| place as u32)
    }
}

#[derive(Clone, Copy)]
struct Entry {
    /// When it was added: the order the keys are listed in.
    order: u64,
    /// Its slot's number, as in a shape: inline first, then the overflow array.
    place: u32,
    attributes: Attributes,
}

/// The keys of a shape that is one object's alone and changes in place (SG2 section 4). It may hold array indices.
#[derive(Default)]
struct Dictionary {
    entries: Map<PropertyKey, Entry>,
    order: BTreeMap<u64, PropertyKey>,
    next_order: u64,
    /// Places of removed keys, used again before new ones.
    free: Vec<u32>,
    /// One more than the highest place ever given.
    places: u32,
}

impl Dictionary {
    /// Adds a key that is not there and returns its place; `None` when every place is taken.
    fn add(&mut self, key: PropertyKey, attributes: Attributes) -> Option<u32> {
        let place = match self.free.pop() {
            Some(place) => place,
            None if self.places < MAX_PLACES => {
                self.places += 1;
                self.places - 1
            }
            None => return None,
        };
        let entry = Entry { order: self.next_order, place, attributes };
        match self.entries.entry(key) {
            hash_map::Entry::Vacant(free) => free.insert(entry),
            hash_map::Entry::Occupied(_) => panic!("the shape has this key"),
        };
        self.order.insert(self.next_order, key);
        self.next_order += 1;
        Some(place)
    }

    fn remove(&mut self, key: PropertyKey) {
        let entry = self.entries.remove(&key).expect("the shape has this key");
        self.order.remove(&entry.order);
        self.free.push(entry.place);
    }
}

/// Whether a `for-in` loop lists the key. A shared shape has no array indices.
fn is_listed(key: PropertyKey, attributes: Attributes) -> bool {
    attributes.contains(Attributes::ENUMERABLE) && !key.is_symbol() && !key.is_private()
}

/// How a shape was made from its parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Step {
    Add(PropertyKey, Attributes),
    Reconfigure(PropertyKey, Attributes),
    SetProto(Option<ProtoId>),
    PreventExtensions,
}

struct Shape {
    root: Root,
    extensible: bool,
    count: u32,
    /// How many of its keys a `for-in` loop lists (`is_listed`). Not kept for a dictionary.
    listed: u32,
    keys: Rc<RefCell<Keys>>,
    /// In place of `count` and `keys`, which then stay empty.
    dictionary: Option<Box<Dictionary>>,
    /// `None` for a root shape and a dictionary.
    made: Option<(ShapeId, Step)>,
    children: Map<Step, ShapeId>,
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
        if let Some(&id) = self.roots.get(&root) {
            return id;
        }
        let id = self.insert(Shape {
            root,
            extensible: true,
            count: 0,
            listed: 0,
            keys: Rc::default(),
            dictionary: None,
            made: None,
            children: Map::default(),
        });
        self.roots.insert(root, id);
        id
    }

    /// The shape `step` leads to, made with `make` the first time.
    fn child(&mut self, from: ShapeId, step: Step, make: impl FnOnce(&Shape) -> Shape) -> ShapeId {
        if let Some(&id) = self.get(from).children.get(&step) {
            return id;
        }
        let shape = Shape { made: Some((from, step)), children: Map::default(), ..make(self.get(from)) };
        let id = self.insert(shape);
        self.shapes[from.at()].as_mut().expect("just read").children.insert(step, id);
        id
    }

    pub fn proto(&self, id: ShapeId) -> Option<ProtoId> {
        self.get(id).root.proto
    }

    #[inline]
    pub fn class(&self, id: ShapeId) -> u8 {
        self.get(id).root.class
    }

    #[inline]
    pub fn is_extensible(&self, id: ShapeId) -> bool {
        self.get(id).extensible
    }

    /// How many properties an object of this shape stores in itself.
    #[inline]
    pub fn inline_slots(&self, id: ShapeId) -> u8 {
        self.get(id).root.inline_slots
    }

    pub fn property_count(&self, id: ShapeId) -> u32 {
        let shape = self.get(id);
        shape.dictionary.as_ref().map_or(shape.count, |dictionary| dictionary.entries.len() as u32)
    }

    pub fn is_dictionary(&self, id: ShapeId) -> bool {
        self.get(id).dictionary.is_some()
    }

    /// The dictionary `id` is, to change it.
    fn dictionary_mut(&mut self, id: ShapeId) -> Option<&mut Shape> {
        let shape = self.shapes[id.at()].as_mut().expect("a shape that was swept");
        shape.dictionary.is_some().then_some(shape)
    }

    /// A shape of one object's own with the properties of `id`, each in the slot it has now, so no value moves.
    /// From then on `add`, `remove`, `reconfigure`, `set_proto` and `prevent_extensions` change it and return the
    /// same id, so no cache may remember what it says about it. Returns `id` if it is a dictionary already.
    pub fn to_dictionary(&mut self, id: ShapeId) -> ShapeId {
        if self.is_dictionary(id) {
            return id;
        }
        let shape = self.get(id);
        let mut dictionary = Box::<Dictionary>::default();
        for &(key, attributes) in &shape.keys.borrow().list[..shape.count as usize] {
            dictionary.add(key, attributes).expect("fewer keys than places");
        }
        let (root, extensible) = (shape.root, shape.extensible);
        self.insert(Shape {
            root,
            extensible,
            count: 0,
            listed: 0,
            keys: Rc::default(),
            dictionary: Some(dictionary),
            made: None,
            children: Map::default(),
        })
    }

    /// How long the overflow array of an object with this shape is: 0, 4, 8, 16, ...
    pub fn overflow_capacity(&self, id: ShapeId) -> u32 {
        let shape = self.get(id);
        let places = shape.dictionary.as_ref().map_or(shape.count, |dictionary| dictionary.places);
        shape.root.overflow_capacity(places)
    }

    /// How many enumerable string keys it has. `None` for a dictionary, which would have to count them.
    #[inline]
    pub fn listed_count(&self, id: ShapeId) -> Option<u32> {
        let shape = self.get(id);
        shape.dictionary.is_none().then_some(shape.listed)
    }

    /// Shows `f` the properties in the order they were added, as `properties` does, until it answers `false`.
    /// `false` when it did, and for a dictionary, of which it is shown nothing. The table must not change meanwhile.
    #[inline]
    pub fn each_shared(&self, id: ShapeId, mut f: impl FnMut(PropertyKey, Property) -> bool) -> bool {
        let shape = self.get(id);
        let keys = shape.keys.borrow();
        shape.dictionary.is_none()
            && keys.list[..shape.count as usize]
                .iter()
                .zip(0..)
                .all(|(&(key, attributes), place)| f(key, Property { slot: shape.root.slot(place), attributes }))
    }

    #[inline]
    pub fn lookup(&self, id: ShapeId, key: PropertyKey) -> Option<Property> {
        let shape = self.get(id);
        if let Some(dictionary) = &shape.dictionary {
            let entry = dictionary.entries.get(&key)?;
            return Some(Property { slot: shape.root.slot(entry.place), attributes: entry.attributes });
        }
        let keys = shape.keys.borrow();
        let place = keys.find(key, shape.count)?;
        Some(Property { slot: shape.root.slot(place), attributes: keys.list[place as usize].1 })
    }

    /// The properties in the order they were added. A dictionary's include array indices and private keys where they
    /// were added: whoever lists an object's keys puts the indices first, in order, and leaves private keys out.
    pub fn properties(&self, id: ShapeId) -> impl Iterator<Item = (PropertyKey, Property)> + '_ {
        let shape = self.get(id);
        let shared = (0..shape.count).map(move |place| {
            let (key, attributes) = shape.keys.borrow().list[place as usize];
            (key, Property { slot: shape.root.slot(place), attributes })
        });
        let own = shape.dictionary.iter().flat_map(move |dictionary| {
            dictionary.order.values().map(move |&key| {
                let entry = dictionary.entries[&key];
                (key, Property { slot: shape.root.slot(entry.place), attributes: entry.attributes })
            })
        });
        shared.chain(own)
    }

    /// The shape after adding `key`. `None` from a shared shape when there are too many for one: the object must
    /// become a dictionary (`to_dictionary`). `None` from a dictionary when every slot is taken: there is nowhere
    /// further to go, so the caller reports that there is no memory. Panics if the shape has the key, if it is not
    /// extensible and the key is not private (a class adds `#x` to a frozen object), or if the key is an array index
    /// and the shape is not a dictionary.
    pub fn add(&mut self, id: ShapeId, key: PropertyKey, attributes: Attributes) -> Option<Added> {
        if let Some(shape) = self.dictionary_mut(id) {
            assert!(shape.extensible || key.is_private(), "the shape is not extensible");
            return shape.add_own(id, key, attributes);
        }
        assert!(key.as_index().is_none(), "an array index is an element");
        let shape = self.get(id);
        assert!(shape.extensible || key.is_private(), "the shape is not extensible");
        let (root, count) = (shape.root, shape.count);
        if count == MAX_PROPERTIES {
            return None;
        }
        let to = self.child(id, Step::Add(key, attributes), |parent| {
            // Looked up only when the step is new: a step that is there was checked when it was made, and
            // following one is what an object literal does every time it runs.
            assert!(parent.keys.borrow().find(key, parent.count).is_none(), "the shape has this key");
            let listed = parent.listed + u32::from(is_listed(key, attributes));
            Shape { count: count + 1, listed, keys: parent.keys_with(key, attributes), ..parent.copy() }
        });
        let grows = root.overflow_capacity(count) != root.overflow_capacity(count + 1);
        Some(Added { to, slot: root.slot(count), grows })
    }

    /// Gives a dictionary an entry for an index the object already holds as an element. Nothing is added to the
    /// object, so one that takes no new keys takes this. Panics unless `id` is a dictionary, the key an index and
    /// not yet in it.
    pub fn move_element(&mut self, id: ShapeId, key: PropertyKey, attributes: Attributes) -> Option<Added> {
        assert!(key.as_index().is_some(), "only an array index is held as an element");
        self.dictionary_mut(id).expect("a dictionary").add_own(id, key, attributes)
    }

    /// The shape after changing the attributes of `key`, which keeps its slot. Panics if the shape lacks it.
    pub fn reconfigure(&mut self, id: ShapeId, key: PropertyKey, attributes: Attributes) -> ShapeId {
        if let Some(shape) = self.dictionary_mut(id) {
            let dictionary = shape.dictionary.as_mut().expect("just seen");
            dictionary.entries.get_mut(&key).expect("the shape has this key").attributes = attributes;
            return id;
        }
        let shape = self.get(id);
        let place = shape.keys.borrow().find(key, shape.count).expect("the shape has this key") as usize;
        if shape.keys.borrow().list[place].1 == attributes {
            return id;
        }
        self.child(id, Step::Reconfigure(key, attributes), |parent| {
            let mut keys = parent.keys.borrow().first(parent.count);
            keys.list[place].1 = attributes;
            let listed = keys.list.iter().filter(|&&(key, attributes)| is_listed(key, attributes)).count() as u32;
            Shape { listed, keys: Rc::new(RefCell::new(keys)), ..parent.copy() }
        })
    }

    pub fn set_proto(&mut self, id: ShapeId, proto: Option<ProtoId>) -> ShapeId {
        if self.proto(id) == proto {
            return id;
        }
        if let Some(shape) = self.dictionary_mut(id) {
            shape.root.proto = proto;
            return id;
        }
        self.child(id, Step::SetProto(proto), |parent| Shape { root: Root { proto, ..parent.root }, ..parent.copy() })
    }

    pub fn prevent_extensions(&mut self, id: ShapeId) -> ShapeId {
        if !self.is_extensible(id) {
            return id;
        }
        if let Some(shape) = self.dictionary_mut(id) {
            shape.extensible = false;
            return id;
        }
        self.child(id, Step::PreventExtensions, |parent| Shape { extensible: false, ..parent.copy() })
    }

    /// The shape after deleting `key`: the same one for a dictionary, and the one before for a shape whose last step
    /// added it. Otherwise `None`, and the object must become a dictionary. Panics if the shape lacks the key.
    ///
    /// The value stays in its slot: whoever stores the object's values empties it now, or it keeps what it points at
    /// alive until the slot is used again.
    pub fn remove(&mut self, id: ShapeId, key: PropertyKey) -> Option<ShapeId> {
        assert!(self.lookup(id, key).is_some(), "the shape has this key");
        if let Some(shape) = self.dictionary_mut(id) {
            shape.dictionary.as_mut().expect("just seen").remove(key);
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
                // A dictionary is in no table but `shapes`, and its root may be another shape's.
                None if shape.dictionary.is_some() => {}
                None => _ = self.roots.remove(&shape.root),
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

    /// Visits every property key referenced by any currently live shape (shared or dictionary).
    pub fn visit_live_keys(&self, mut visit: impl FnMut(PropertyKey)) {
        for shape in self.shapes.iter().flatten() {
            if let Some(dictionary) = &shape.dictionary {
                for &key in dictionary.entries.keys() {
                    visit(key);
                }
            } else {
                let keys = shape.keys.borrow();
                for &(key, _) in &keys.list[..shape.count as usize] {
                    visit(key);
                }
            }
        }
    }
}

impl Root {
    fn slot(self, place: u32) -> SlotIndex {
        match place.checked_sub(u32::from(self.inline_slots)) {
            None => SlotIndex::inline(place as u8),
            Some(place) => SlotIndex::overflow(place),
        }
    }

    fn overflow_capacity(self, count: u32) -> u32 {
        match count.saturating_sub(u32::from(self.inline_slots)) {
            0 => 0,
            overflow => overflow.next_power_of_two().max(4),
        }
    }
}

impl Shape {
    /// Adds a key to the dictionary this shape, `id`, is.
    fn add_own(&mut self, id: ShapeId, key: PropertyKey, attributes: Attributes) -> Option<Added> {
        let root = self.root;
        let dictionary = self.dictionary.as_mut().expect("a dictionary");
        let before = root.overflow_capacity(dictionary.places);
        let place = dictionary.add(key, attributes)?;
        let grows = before != root.overflow_capacity(dictionary.places);
        Some(Added { to: id, slot: root.slot(place), grows })
    }

    /// The same object description, with no place in the tree yet.
    fn copy(&self) -> Shape {
        Shape {
            root: self.root,
            extensible: self.extensible,
            count: self.count,
            listed: self.listed,
            keys: Rc::clone(&self.keys),
            dictionary: None,
            made: None,
            children: Map::default(),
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

    const PLAIN: Root = Root { proto: None, class: 0, inline_slots: 4 };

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
}
