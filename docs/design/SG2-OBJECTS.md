# SG2: shapes and objects (design)

Status: built in `crates/sg-object`: the shape table (section 2), objects with own properties (section 3),
dictionary mode (section 4), prototypes with the two lookups (section 5), elements (section 6.1) and the
operations that check attributes (section 6.2), arrays (section 6.3), sealing, freezing and a store with
another receiver (section 6.4), and primitives, globals and reserved slots (section 6).
Together they answer the requests in section 7.1 of the interpreter's design note (`SG3-INTERPRETER.md`, which
comes with the interpreter's own change and is not in the tree yet). Builds on `SG1-VALUES-HEAP.md`.

## 1. Scope

SG2 owns property keys, shapes, property storage (inline slots, the overflow array, dictionary mode), elements
kinds, prototype validity cells, and the slow-path lookups the interpreter's caches are filled from. `sg-object`
forbids unsafe code; everything that touches memory goes through `sg-heap`'s handles.

## 2. Keys and the shape table (built)

- `PropertyKey` is 8 bytes, `Copy`, compared by its bits: an interned string, a symbol or an array index. It is not a
  heap pointer, so a collection never changes it. An index up to 2^32 - 2 is always an element and never appears in a
  shape; the atom table must hand such a string out as an index key.
- A shape is: the prototype (`ProtoId`), the class (ordinary, array, function, ...), whether new keys are allowed,
  and the own keys in the order they were added, each with its attributes. A key's place in that order is its slot:
  the first `inline_slots` are in the object, the rest in its overflow array, which grows 4, 8, 16, ...
- Shapes are interned by how they were made: the same steps from the same root give the same `ShapeId`. A step adds
  a key, changes a key's attributes, changes the prototype, forbids new keys, or seals. A shape never changes in
  place.
- `WRITABLE` says whether a value can be written, and an accessor has no value: no property is both, and the
  table panics if it is given one. So a store asks `WRITABLE` alone.
- `properties` lists names and symbols together in the order they were added. Script wants the names first and
  then the symbols; `Objects::own_property_keys` splits them.
- The key hash is `key * constant`, folded, with no seed for the process. `places` holds at most 1,024 keys. A
  shape's `children` and the root map have no bound, and a page chooses its keys only by the order it interns
  strings in: to put n keys in one bucket of a table of m it has to intern about n * m strings. OPEN, to settle
  before this is in a shipped build: a seeded hasher for those two maps, if that cost is too low a bar.
- Shapes on one line of additions share one key list (each sees a prefix), so building an object with n keys costs
  O(n) memory, not O(n^2). A branch copies the prefix it needs. Lookup is a scan up to 8 keys and a hash map above.
- Deleting the newest key steps back to the parent shape. Any other delete, or more than 1,024 keys, makes the object
  a dictionary (section 4).
- `sweep(is_live)` frees every shape that no live object has and no live shape was made from, and returns the ids.
  Ids are reused after that, so whoever caches an id clears those entries before script runs again. Nothing frees
  a shape behind the caller's back: `Objects::sweep_shapes` walks the heap for the shapes in use, and is called
  after `Heap::collect`. A collection the heap starts on its own frees objects and no shapes.
  It also cuts each shared key list back to the keys a live shape still has.

## 3. The object header

SG1 reserved the second header word. Its low 32 bits are the `ShapeId`, the next 8 the elements kind, so one load
gives the interpreter both. The elements kind is beside the shape, not in it: putting it in would multiply the
transition tree by the number of kinds.

Slots (built): slot 0 is the overflow array, slot 1 the elements array, and the inline slots follow, so inline slot
i is heap slot 2 + i whatever the shape. Both arrays are heap objects of kind `KIND_STORE`, with slots and no shape.
`Objects::load` and `store` on an existing slot never allocate. `define_own` allocates only when the overflow array
is too short, which `Added.grows` predicts; an array that deleted keys left longer than the shape needs is kept, so
an array is never shorter than `overflow_capacity` of the object's shape. If that allocation fails the object is
unchanged. `define_own` and `delete_own` are storage only: whether the old attributes allow the change is the
caller's question (the ordinary-object methods of a later slice).

## 4. Dictionary mode

Built. An object becomes a dictionary when a key other than its newest is deleted, when it gets key 1,025, or when
its shape has had 32 steps that are not additions (below). It never goes back. A dictionary is a shape id that one
object owns, with a hash table from key to (slot, attributes) kept in the shape table, so every reader (`lookup`,
`properties`, `proto`) works on it unchanged. It changes in place: adding, deleting, new attributes, a new prototype
all keep the id. So **the rule "one id, one layout" holds for every id except a dictionary's**, and a cache must ask
`is_dictionary` before it remembers an id: a dictionary receiver answers `Uncacheable` for its own keys.

Its values still live in numbered slots, and a key keeps its slot until it is deleted; the slot then goes to the
next key added. So a prototype in dictionary mode can still answer a lookup with a slot the caller may cache while
the validity cell lives. Keys are listed in the order they were added. Deleting never allocates. Turning into a
dictionary moves no value. A dead object's dictionary is freed by `sweep_shapes` like any shape.

**Steps that are not additions are bounded** (`MAX_CHANGES`, 32). New attributes, another prototype, a ban on
new keys and sealing each make a shape, and unlike additions nothing limits how many an object can ask for:
one object changing an attribute back and forth made 10,101 shapes from 101 in the reviewer's measurement,
each a copy of the key list, and a sweep freed none, because each is an ancestor of the live one. A shape
counts such steps from its root, and at the limit the next one is made in a fresh dictionary instead: the
four functions answer with it, and `Objects` gives it to the one object being changed. Steps up to the limit
are shared as before, additions do not count, and a change that changes nothing is no step. The same test
now ends with at most 134 shapes, and 1 after a sweep. This also keeps the table from ever reaching 2^32 ids
by this road.

## 5. Prototypes and validity cells

Built: `Objects::as_prototype`, `lookup_get`, `lookup_set`, `store_transition`, `load_from`, `is_valid`, `get`,
`collect`.

- `ProtoId` (the interpreter's `HolderId`) indexes a table of prototype records. A record holds a handle to the
  object, its shape, its parent and the prototypes directly below it. It is not a shape id.
- An object gets a record the first time it becomes a prototype, and **becomes a dictionary** then: its shape is
  its own, which is where its number is kept, and its keys change in place under one id. A prototype read
  directly is still cached: `lookup_get` answers its own keys as `Proto` with itself as holder and its own cell.
  Stores to a prototype are `Uncacheable` for now. OPEN: measure static-method and static-counter code before
  adding a store answer with a cell.
- One cell per prototype object, covering that object and every prototype above it. It dies when a key is added to,
  removed from or reconfigured on any of them, or when one of them gets another prototype. Storing a new value in an
  existing data property does not kill it. A change to a prototype walks to every prototype below it.
  `Objects::invalidations` counts cells that had been given out and were killed. OPEN: count them on the benchmark
  set; if class setup code kills cells often, split to one per (prototype, key).
- A cell is a record's number and that slot's count of deaths, 8 bytes, checked with one load and one compare. The
  count is never lowered, also not when the slot gets another prototype, so a dead cell stays dead. A slot that
  reaches 2^32 - 1 deaths is retired: it gives out no more cells and is not reused.
- **A prototype lives as long as an object made from it.** That edge is in the shape table, where the heap cannot
  see it, and a record's handle is weak. `Objects::collect` runs `Heap::collect_with`, which asks for each object
  reached which prototype its shape names, then frees the records whose object died and the shapes nothing has.
  The heap's own collections keep every prototype. So the embedder has to call `Objects::collect` now and then.
  OPEN: a hook the heap calls in its own full collections, once nothing allocates while it holds the shape table.
- A `ProtoId` is good while its object is alive. `create` and `set_proto` panic for one that was collected, but
  cannot tell a number that was given to another prototype since: ask `as_prototype` for it at the point of use.
- `set_proto` refuses to make an object its own ancestor.

## 6. Primitives, globals, reserved slots, elements

Built: `Objects::primitive_shape`, `lookup_get_from`; `set_global_object`, `global_cell`, `global_state`,
`load_global`, `store_global`; `Root::reserved`; `KIND_FIRST_FREE`.

- **Primitives.** `primitive_shape(proto, class)` gives the shape that stands for every string (or number, boolean,
  symbol, bigint): a root shape with that prototype and no properties. No object has it, so the realm pins it and
  holds its prototype. `lookup_get_from(shape, key)` is `lookup_get` for such a receiver: the answer is `Proto`,
  `Getter` or `Absent` under the prototype's cell, so `"x".charCodeAt` caches like any method.
- **Globals.** One object per realm is the global object: a dictionary from then on, held by the realm. A name on
  it has a cell, which can be asked for before the name exists and is never reused. The cell's state is missing,
  mutable (a writable data property), constant (a read-only one) or accessor, with the slot of the global object
  the value is in. Every define and delete on the global object brings the cell up to date; a new value does not
  touch it, since the value is read from the slot. A global read is the state and one load. The value is not
  copied anywhere: the property and the cell are one slot. Top-level `let` and `const` are not properties of the
  global object and are the interpreter's.
- **Slots an object keeps for itself.** `Root::reserved` leading inline slots never hold a property: a function's
  code and environment, a wrapper's value. Properties start after them, and a dictionary leaves them alone.
- **Kinds.** Heap kinds from `KIND_FIRST_FREE` up are the embedder's, for things with no shape (an environment, a
  generator's saved registers). A collection and a sweep read the shape word of `KIND_OBJECT` only.

### 6.1 Elements (built)

`Objects::get_index`, `get_own_index`, `set_index`, `define_index`, `delete_index`, `own_indices`, `elements_kind`,
`elements_len`, `reserve_elements`.

- A property whose key is an array index is an element. Elements are in heap slot 1 of the object, by number, and
  never in the shape.
- The kind is the byte above the shape id in the header word: packed or holey, each for int32, number and any value,
  then dictionary. It says what is known of the elements and only ever becomes less exact. Storing a double in an
  int32 array, or leaving an index out, changes the kind and copies nothing, because every kind stores a `Value`.
  OPEN: raw doubles, if SG6 wants them.
- The elements' length (one past the highest index stored) is the shape word of the elements array. Slots past it hold
  nothing that counts. A hole inside it is the `hole` value of SG1 section 3; `get_index` reports it as absent and
  the caller goes up the prototypes. A delete leaves a hole, also at the end.
- A store past the end grows the array to one and a half times what is needed, plus 16. A store 1,024 or more past
  the end of the array's memory makes a dictionary instead, and so does an element that is not plain data
  (read-only, hidden, fixed or an accessor). A dictionary is pairs of (index with attributes, value) in index order,
  found by binary search; an insert moves the pairs after it. It never becomes an array again. OPEN: a hash table
  if sparse arrays show up in a profile; a frozen array is a dictionary today.
- `set_index` is the short way: it stores to an array and says no to anything else (a dictionary, a store that would
  make one, a new index on an object that takes none). `define_index` is the long way and does all of it.
- `set_index` does not look at the prototypes. It does not have to while no prototype has an element, which
  `Objects::any_prototype_has_elements` says: the flag goes up the first time an object that is a prototype gets
  an element, or an object that has elements becomes a prototype, and never comes down. From then on `set_index`
  leaves every new index to `set` (section 6.2), so a `true` from it is always the whole assignment.
- An array's own `length` (section 6.3) can be more than the elements array's, never less.

### 6.2 Properties as script sees them (built)

`Objects::get_own_property`, `define_property`, `delete`, `set`, `own_property_keys`, `pair`, `getter`, `setter`.
These take a name, a symbol or an array index, and check attributes; `define_own` and `define_index` below them
check nothing. None of them calls a function: a getter or a setter is handed back.

- An accessor property's slot holds a pair, a heap object of kind `KIND_PAIR` with the getter and the setter. A
  define that changes one of them writes the pair in place, so a cached `Getter` answer stays good: it reads the
  pair from the slot and the function from the pair every time.
- `define_property` is the specification's ValidateAndApplyPropertyDescriptor. The test holds it against a
  transcription of those steps through 40,000 random defines and deletes. Whether two different strings (or
  bigints) are the same value is asked of the caller, since strings are not this crate's.
- `set` is OrdinarySet with the object as its own receiver: the nearest property on the chain decides. It answers
  done, refused, or the setter to call. Another receiver (`Reflect.set`, `super.x = v`) is not built.
- `own_property_keys`: indices going up, then names, then symbols, the last two in the order they were added.
- OPEN: `set` and `get` walk the chain object by object for an index, and `set` for a name too. That is the slow
  path by design; if a profile shows it, names can use the shape walk `lookup_set` already has.

### 6.3 Arrays (built)

`Objects::create_array`, `is_array`, `array_length`, `set_array_length`; `CLASS_ARRAY`; `Stored::Length`.

- An array is an object whose root has `CLASS_ARRAY`, made by `create_array` only. So no array shares a shape
  with an object that is not one, and what a cache learns for a shape is true of arrays or of none.
- **The length is an ordinary own property**: writable, not enumerable, not configurable, the first property the
  array gets and therefore in the first slot, which must be in the object. It holds a number, an int32 when it
  fits. A read needs nothing special: `lookup_get` answers `Own` with that slot, and `arr.length` caches by shape
  like `obj.x`. Every array has it under the same key, which the first `create_array` fixes.
- **A store to it is not ordinary**, so `lookup_set` answers `Uncacheable` for it. `set` and `define_property` do
  what the specification's ArraySetLength does: a greater length is just written (nothing is allocated and the
  new indices are absent); a lesser one deletes the elements from the top down, and stops just past one that
  cannot be deleted. The value has to be a length already. `set` hands anything else back as `Stored::Length`,
  because the conversion can run script or throw; `define_property` panics.
- **An element at or past the length raises it**, in both `set_index` and `define_index`, so the two can never
  disagree. In an array of values `set_index` appends with one more write than for an object.
- **A length that cannot change** takes no element at or past it. Only the long way asks, so making the length
  read-only also makes the elements a dictionary, which `set_index` always declines. OPEN: a frozen or
  fixed-length array is slow; give it a bit in the header if that shows.
- The test holds 150 arrays against a transcription of the specification through 45,000 random stores, defines,
  deletes and lengths.
- Not built: the methods (`push`, `splice`, ...), which are the interpreter's and use these; a species or
  subclass check, which is not this crate's.

### 6.4 Sealing, freezing, and a store with another receiver (built)

`Objects::set_integrity`, `test_integrity`, `Integrity::{Sealed, Frozen}`; `Objects::set_with_receiver`;
`ShapeTable::set_integrity`, `has_integrity`.

- **Sealing or freezing is one step in the shape tree**, whatever the number of keys: the new shape takes no
  keys and has its own copy of the key list with every property fixed, and for freezing every value read-only.
  Objects of one shape get the same sealed shape, so 1,000 frozen objects from one literal still share a shape
  and their reads still cache. Going key by key with `reconfigure` would make a shape, and a copy of the list,
  per key. A dictionary is changed in place. Every property keeps its slot.
- **A read-only value is all a lookup can see of it.** Freezing a prototype kills its cells if it had a writable
  value, because a store through it was cached on the word that nothing above refuses. Sealing kills none, and
  neither does freezing what is frozen. A frozen global object's cells go from `Mutable` to `Constant`.
- **Elements keep attributes only in a dictionary**, so an object with elements gets one, and so does a frozen
  array even with none (its length cannot change; section 6.3). An object with no elements gets no store.
- Only the change of the elements can run out of memory, and it goes first: a failure leaves the object as it was.
- `test_integrity` asks the object as it is, so an object that was closed by hand counts.
- **`set_with_receiver` is the specification's OrdinarySet**, and `set` is it with the object as its own
  receiver. The object and its prototypes say whether a setter takes the store or a read-only value refuses it;
  otherwise the receiver's own property takes the value and keeps its attributes, or is made as plain data. A
  receiver whose property is an accessor or read-only refuses, and so does one that takes no keys or is not an
  object. A receiver that is an array is asked through its length like any other store to it.
- Costs twice what the old `set` did for an object's own writable property: it is found once on the way up and
  once as the receiver's. That is the slow path; the cached store does not come here. OPEN: skip the second
  lookup when the receiver is the object, if it shows.
- The test holds 100 worlds of five objects (a chain of three, a loner and an array) through 40,000 random
  defines, deletes, seals and assignments, each assignment and seal against the specification's steps read off
  the objects as they were.

## 7. Order of work

Built: 1. keys and the shape table; 2. objects on the heap with own properties; 3. dictionary mode; 4. prototype
records, validity cells, `lookup_get` and `lookup_set`; 5. elements and their kinds; 6. accessor pairs and the
operations that check attributes; 7. global cells, the fixed shapes of primitives, and reserved slots; 8. the
array class and its `length`; 9. sealing, freezing, and a store with another receiver; 10. a bound on the steps
that are not additions.

Next: strings (ropes or an append buffer from the start), when the interpreter's measurements are in.
