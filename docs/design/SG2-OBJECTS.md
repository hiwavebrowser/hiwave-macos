# SG2: shapes and objects (design)

Status: the shape table, objects on the heap (`crates/sg-object`) and the interpreter's store on them (`crates/sg-store`)
are built. What sections 3 to 6 say beyond that are decisions for the slices that follow; they answer the requests in section 7.1 of the interpreter's design note (`SG3-INTERPRETER.md`, which
comes with the interpreter's own change and is not in the tree yet). Builds on `SG1-VALUES-HEAP.md`.

## 1. Scope

SG2 owns property keys, shapes, property storage (inline slots, the overflow array, dictionary mode), elements
kinds, prototype validity cells, and the slow-path lookups the interpreter's caches are filled from. `sg-object`
forbids unsafe code; everything that touches memory goes through `sg-heap`'s handles.

## 2. Keys and the shape table (built)

- `PropertyKey` is 8 bytes, `Copy`, compared by its bits: an interned string, a symbol, a private name or an array
  index. It is not a heap pointer, so a collection never changes it. An index up to 2^32 - 2 is always an element and
  appears in no shared shape, only in a dictionary; the atom table must hand such a string out as an index key.
- A shape is: the prototype (`ProtoId`), the class (ordinary, array, function, ...), whether new keys are allowed,
  and the own keys in the order they were added, each with its attributes. A key's place in that order is its slot:
  the first `inline_slots` are in the object, the rest in its overflow array, which grows 4, 8, 16, ...
- Shapes are interned by how they were made: the same steps from the same root give the same `ShapeId`. A step adds
  a key, changes a key's attributes, changes the prototype, or forbids new keys. A shared shape never changes in
  place; a dictionary (section 4) does. A private name is added even where new keys are forbidden.
- Shapes on one line of additions share one key list (each sees a prefix), so building an object with n keys costs
  O(n) memory, not O(n^2). A branch copies the prefix it needs. Lookup is a scan up to 8 keys and a hash map above.
- Deleting the newest key steps back to the parent shape. Any other delete, or more than 1,024 keys, makes the object
  a dictionary (section 4).
- `sweep(is_live)` frees every shape that no live object has and no live shape was made from, and returns the ids.
  Ids are reused after that, so whoever caches an id clears those entries before script runs again. The heap calls it
  after an old-space collection; a scavenge never frees a shape.
  It also cuts each shared key list back to the keys a live shape still has.

## 3. The object header

SG1 reserved the second header word. Its low 32 bits are the `ShapeId`, the next 8 the elements kind, so one load
gives the interpreter both. The elements kind is beside the shape, not in it: putting it in would multiply the
transition tree by the number of kinds.

Slots: an object's inline slots come first, then one slot for the overflow array and one for the elements array
(both ordinary heap objects). `load` and `store` on an existing slot never allocate; adding a key allocates only
when `Added.grows` says the overflow array must be replaced by a longer one.

## 4. Dictionary mode

A dictionary object has a shape of its own that no other object shares, and a hash table from key to (slot,
attributes) beside its slots. That shape changes in place, so a cache must never remember what it holds. It keeps
the keys in the order added, gives a removed key's slot to the next new one, and may hold array indices (a sparse
element, or one whose attributes are not the default). Its values still live in numbered slots, so a prototype in
dictionary mode can still answer a lookup with a slot the caller may cache while the validity cell lives. A dictionary
receiver answers `Uncacheable` for every key, its own, inherited or absent: a key added to it or a change of its
prototype leaves its `ShapeId` as it was, so anything cached about it would go stale.

Open for the store: each dictionary object has its own entry in the shape table, freed only by the sweep after an
old-space collection. Many short-lived objects that delete a key could grow the table without causing one, so the
store needs a trigger of its own.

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
  value of SG1 section 3 and the caller goes up the prototype chain. Built so far (`sg_object::object`): packed and
  holey of any value. An index more than 1,024 past the last element, or with attributes that are not an
  assignment's, is kept in the object's dictionary instead. So is an index from 1,024 on that the array would have
  to grow for while fewer than one in eight of the indices it would cover were there.

## 6a. Open in the store (`sg-store`), before it is the default

- A string is read where it lies. Text is two bytes a unit, and every addition makes a whole new string.
- The prototype is an object slot. It moves into the shape, with validity cells, before any inline cache.
- The shape table is never swept, and atoms are kept for good.

## 7. Order of work

1. Keys and the shape table (this document's section 2).
2. Objects on the heap: shape in the header, inline and overflow slots, own-property get, set, define and delete.
3. Prototype records and validity cells; `lookup_get` and `lookup_set` with what a cache may remember.
4. Dictionary mode. 5. Elements kinds. 6. Accessors. 7. Globals and primitive shapes.
