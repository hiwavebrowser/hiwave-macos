# Patch: a name read finds its binding once, and a global read remembers it is not a late lexical (`name-resolution`)

**Why.** Overlap item 4 (`findings/OVERLAP-2026-12.md`): global and lexical name resolution is 3.0% of
Speedometer and 5.3% of JetStream's worst seven (octane-zlib 16.8%, richards 9.4%).
- **zlib**: reads of an outer function's `var` (the asm.js module's heap views) are `GetName` on a
  `Stack` locator. Each read cloned the locator, then walked the environment chain from its tip to
  the binding's environment twice: once in `find_runtime_binding` (the deleted-binding check) and
  once in `get_binding` (the value).
- **richards**: reads of global object names are `GetNameGlobal`. Once any script has a top-level
  `let`/`const`/`class` (the realm's global scope is not empty), each read hashed the name into the
  realm's late-lexical table (`global-lexical-scope`'s `late_global_lexical`).

**What.**
- `Context::get_name_fast(site)`, used by `GetName`. It reads a declarative binding (one on the
  chain, or the realm's global lexical one) from the code block's locator in place, with no clone.
  It finds the binding's environment once. The conditions are those under which
  `find_runtime_binding` leaves the locator as compiled:
  - the tip environment is declarative and neither `with` nor eval-poisoned;
  - the binding is not deleted.

  Anything else (an object environment at the index, an uninitialized binding, a global object
  name) takes the full path, which also raises the errors.
- A late-lexical memo per binding in the code block (`late_lexical_memo`). It holds the realm's
  `late_lexical_key`, which is a unique realm id plus the global scope's binding count, from the
  last time that binding's name was looked up and found not to be a global lexical binding. The
  scope only grows, so while the key is unchanged the lookup is skipped. A later script's
  `let`/`const`/`class` changes the count and the next read looks again.
  - `find_runtime_binding_at(locator, site)` passes the site down. `GetName`, `GetNameGlobal`,
    `GetLocator`, `GetNameAndLocator`, `GetNameOrUndefined` and `SetName` use it.
    `find_runtime_binding` without a site is unchanged.
- Two vm-stats counters (`RUSTKIT_VM_STATS=1`): late-lexical lookups and name environment lookups
  (`environment_expect`), read by `rustkit_js::vm_stats_name_lookups`.

**Tests.**
- `crates/rustkit-js/tests/name_resolution_lookups.rs` counts lookups a read. Before: an outer
  variable read took 2 environment lookups and a global read took 1 late-lexical lookup. After: 1
  and 0.
- `crates/rustkit-js/tests/name_resolution.rs` runs `name_resolution_probe.js` against Chrome for
  Testing 148.0.7778.216's text (`tools/parity_oracle/name_resolution_log.mjs`). The probe is
  several classic scripts in order, covering:
  - a later `let` that shadows a global property read by warmed sites;
  - a `const` and an assignment to it;
  - a global deleted and re-created;
  - a getter on the global object replaced by a data property;
  - `with` (has, has not, loses part-way, @@unscopables, shadows a global);
  - vars a direct eval adds, shadows or deletes;
  - TDZ reads by a closure;
  - outer variables in loops.
