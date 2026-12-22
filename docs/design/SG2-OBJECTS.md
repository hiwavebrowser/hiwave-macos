# SG2: shapes and objects (design)

Status: the shape table (section 2), objects with own properties (section 3) and dictionary mode (section 4) are
built in `crates/sg-object`. Sections 5 and 6 are decisions for the slices that follow; they answer the requests in
`SG3-INTERPRETER.md` section 7.1. Builds on `SG1-VALUES-HEAP.md`.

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
  a key, changes a key's attributes, changes the prototype, or forbids new keys. A shape never changes in place.
- Shapes on one line of additions share one key list (each sees a prefix), so building an object with n keys costs
  O(n) memory, not O(n^2). A branch copies the prefix it needs. Lookup is a scan up to 8 keys and a hash map above.
- Deleting the newest key steps back to the parent shape. Any other delete, or more than 1,024 keys, makes the object
  a dictionary (section 4).
- `sweep(is_live)` frees every shape that no live object has and no live shape was made from, and returns the ids.
  Ids are reused after that, so whoever caches an id clears those entries before script runs again. Nothing frees
  a shape behind the caller's back: `Objects::sweep_shapes` walks the heap for the shapes in use, and is called
  after `Heap::collect`. A collection the heap starts on its own frees objects and no shapes.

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

Built. An object becomes a dictionary when a key other than its newest is deleted, or when it gets key 1,025. It
never goes back. A dictionary is a shape id that one object owns, with a hash table from key to (slot, attributes)
kept in the shape table, so every reader (`lookup`, `properties`, `proto`) works on it unchanged. It changes in
place: adding, deleting, new attributes, a new prototype all keep the id. So **the rule "one id, one layout" holds
for every id except a dictionary's**, and a cache must ask `is_dictionary` before it remembers an id: a dictionary
receiver answers `Uncacheable` for its own keys.

Its values still live in numbered slots, and a key keeps its slot until it is deleted; the slot then goes to the
next key added. So a prototype in dictionary mode can still answer a lookup with a slot the caller may cache while
the validity cell lives. Keys are listed in the order they were added. Deleting never allocates. Turning into a
dictionary moves no value. A dead object's dictionary is freed by `sweep_shapes` like any shape.

## 5. Prototypes and validity cells

- `ProtoId` (the interpreter's `HolderId`) indexes a table of prototype records. A record holds a persistent handle to
  the object and its validity cell, so `holder(id)` is one load. It is not a shape id: two prototypes can share a shape.
- An object gets a record the first time it becomes a prototype.
- One cell per prototype object, covering that object and every prototype above it. It dies when a key is added to,
  removed from or reconfigured on any of them, or when one of them gets another prototype. Storing a new value in an
  existing data property does not kill it. OPEN: count invalidations on the benchmark set; if class setup code kills
  cells often, split to one per (prototype, key).

## 6. Primitives, globals, elements

- Strings, numbers, booleans, symbols and bigints each have one fixed shape whose prototype is their wrapper prototype.
- A global is a slot in a table of persistent roots, with a state (missing, mutable, constant). The slot never moves.
- Elements kinds: packed and holey, each for int32, double and any value, then dictionary. A hole reads as the `hole`
  value of SG1 section 3 and the caller goes up the prototype chain.

## 7. Order of work

1. Keys and the shape table (this document's section 2).
2. Objects on the heap: shape in the header, inline and overflow slots, own-property get, set, define and delete.
3. Prototype records and validity cells; `lookup_get` and `lookup_set` with what a cache may remember.
4. Dictionary mode. 5. Elements kinds. 6. Accessors. 7. Globals and primitive shapes.
