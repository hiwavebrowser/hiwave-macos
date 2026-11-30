# Patch: a monomorphic property read is one address compare, and borrows its receiver (`ic-mono`, `ic-hit`)

**Why.** JS speed track S0-3 (INLINE-CACHE). A `GetPropertyByName` that hits its
inline cache cost ~365 instructions on legion5 (callgrind, the `prop_read_hit`
micro, empty-loop floor subtracted), 11x V8 Ignition's per-read time. Two parts
of that were pure overhead on the common case of a site that has seen one shape:
`InlineCache::get` borrowed the entry list, upgraded a weak shape per entry and
cloned the matched one (~57), and `base_class` cloned the receiver's handle
(a reference-count increment and decrement on every read).

**What.**
- `src/vm/inline_cache/mod.rs`: the site's first cached shape is also held
  STRONGLY (`mono_shape`), with its address, slot and (for a prototype slot)
  its prototype's shape and address beside it. Holding it strongly is what
  makes the bare address compare sound: no other shape can get that address
  while it is cached. It mirrors the first entry exactly: updated when that
  entry's slot is, cleared when the entry is dropped as stale or the site goes
  megamorphic. `mono_hit(addr)` is the one-compare check. Marked
  `HIWAVE PATCH (ic-mono)`.
- `src/value/mod.rs`, `inner/nan_boxed.rs`, `inner/legacy.rs`:
  `JsValue::as_object_ref`, a borrowed, never-dropped view of the held object
  (`ObjectRef`, lifetime tied to the value). Marked `HIWAVE PATCH (ic-hit)`.
- `src/vm/opcode/get/property.rs`, `get_by_name`: an object receiver is
  borrowed, not cloned; the mono check runs first (a prototype slot also
  needs the prototype's shape now to be the cached one, as `get` checks), and
  anything else takes the old lookup unchanged.
- `src/vm/stats.rs`: `ic_list_lookups`, lookups that walked an entry list,
  counted only with `RUSTKIT_VM_STATS=1`.

**Cost.** A site keeps its first shape (and through it that shape's
prototype) alive while the code block lives, where before it held it weakly.

**Tests.** `crates/rustkit-js/tests/ic_mono_hit.rs`: 999 hits on one shape
walk the list at most 3 times (1002 without the patch), each reads its own
object's value, and a second shape still reads right. The existing IC tests
(`ic_set_dedupe.rs` and the rest of rustkit-js) pass unchanged. The
`jsvalue-enum` (legacy) representation is not built by default and was not
compiled here.
