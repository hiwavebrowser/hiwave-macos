# SG3: bytecode, interpreter and inline caches (design)

Status: draft for review. Builds on `SG1-VALUES-HEAP.md`. Section 7 is what SG3 needs from SG2's shapes and SG1's
heap; it needs the agreement of whoever builds those. Items marked OPEN need a decision or a measurement. Every
number is from `sg3-spikes/dispatch.rs` (how it was measured: section 2.1). No benchmark special-casing.

## 1. Scope

SG3 owns `sg-bytecode` (instruction set, assembler, verifier, compiler from the parser's tree) and `sg-vm` (the
interpreter loop, frames, calls, exceptions, generators, inline caches, feedback). Both are `forbid(unsafe_code)`:
the spikes say what that costs. It does not own shapes, property storage or elements (SG2) or builtins (SG4).

## 2. Dispatch, encoding, register access: measured

### 2.1 Method

PENDING: the numbers are being measured; the file is in this PR.

### 2.2 What it decides

PENDING.

Rejected without a spike: `become` (explicit tail calls) and computed goto do not exist in stable Rust; inline
assembly would put unsafe code in `sg-vm`. A baseline JIT removes dispatch altogether, so the interpreter should stay
simple rather than chase the last 10%.

## 3. Bytecode

- **One instruction is one `Op`, a Rust enum of 8 bytes.** Code is `[Op]`. Every index is an instruction boundary, an
  unknown opcode cannot exist, and `match` is exhaustive. Jump targets, handler ranges, source positions and later
  deopt points are all instruction indices.
- **Registers.** Three-address, `u8` operands, so a frame has 256 near registers. A function with more locals keeps
  the rest in far registers, reached only by `LoadFar`/`StoreFar`.
- **Constants** are per function: doubles and strings. An int32 is inline in `LoadInt`.
- **Compare-and-branch is one instruction** with a 16-bit reach; when a function is too long for that, it is compiled
  again with separate compares. There are `JumpNotLt` forms because `!(a < b)` is not `a >= b` when either is NaN.
- **Back-edges are `Loop`**, every other jump goes forward. Section 6 relies on this.
- **Text form.** `Display` writes it, `assemble` reads it, and a test round-trips every instruction.
- **Source positions** are a side table (instruction index to line and column), read only when an error or the
  debugger asks.

**The verifier** runs once per function before it can execute. It checks: registers below the frame's count; a call
window inside the frame; constant, name, function and feedback indices in range and of the right kind; jumps in the
code, `Loop` only backwards and all others only forwards; the last instruction does not continue; handler ranges
non-empty with their target after them. In safe Rust a miss is a panic and not memory corruption, but the JIT will
rely on the same facts, and bytecode read back from a disk cache must pass it.

**The compiler** reuses the parser and its scope analysis, which already says which bindings are captured. Uncaptured
bindings are registers; captured ones are slots of heap environments. A binding is checked for the temporal dead zone
only where the compiler cannot see that it is initialised. Functions compile on first call, including functions
inside `eval` and `new Function` code: compiling those eagerly is what makes large evaluated sources expensive on the
fork.

## 4. Frames, calls and the stack

- **One contiguous register stack** of values, plus a separate `Vec` of frame records (function, pc, base, result
  register, argument count, flags). No Rust recursion for a call from JavaScript to JavaScript and no heap object per call.
- **A call window** is consecutive registers at the top of the caller's frame: callee, `this`, arguments. The callee's
  frame starts at the window, so arguments are not copied: register 0 is the callee, 1 is `this`, 2 onwards are the
  parameters. Missing parameters and every other register are set to `undefined` on entry.
- **Extra arguments** are dropped by being overwritten, unless the function uses `arguments` or rest parameters.
  Then its frame starts above the window (callee, `this` and parameters are copied up) and the frame record says
  where the full list is.
- **`new`** passes `new.target` in a hidden register of the callee's frame when the callee uses it.
- **Spread and `apply`** use a separate instruction that takes an array, since a window holds at most 253 arguments.
- **Native functions** follow SG1 section 5: `fn(&CallCtx, this, args, callee, new_target) -> Result<Local, Exception>`.
  `args` is a view of the window, which is already rooted. A native that calls back in enters a new run of the loop,
  which stops when its own first frame returns; only this recursion uses native stack, and it is checked against a
  byte budget at entry, as the fork does.
- **Depth limits**: register stack exhausted or too many frames gives a catchable `RangeError`.

**Scanning with a moving collector.** Every register below the stack's top holds a valid value at all times, so the
collector scans that range and rewrites it: precise, with no stack maps. That is why a new frame is filled with
`undefined`: a stale word above the last collection's top could be a dangling pointer. A dead register can keep an
object alive until its frame returns or reuses it; the compiler reuses temporaries, so the effect is small. Because
a callee's frame overlaps the caller's temporaries, `top` never drops below the caller's own end while a callee runs:
the caller's registers above the window are scanned again when it resumes, so they must not have gone stale. The loop
holds the window as `&[Cell<Value>; 256]`; `Cell` is what lets the collector rewrite a register under a shared
borrow in safe code. Rules for the loop: a value read from a register is not used after anything that can allocate;
it is read again. The current environment is an ordinary register, so it is scanned too.

## 5. Exceptions, generators, async

- **Exceptions.** The thrown value is in the realm's rooted slot (SG1). The loop looks up the pc in the function's
  handler table (inner ranges first), stores the value in the handler's register and continues there, or pops the
  frame and repeats. Nothing is paid on entry to a `try`. Each block's environment has its own register, so there is
  no environment to restore.
- **`finally`** is compiled once: each way out records a small integer and a value in two registers and jumps to the
  block, which ends in a jump by that integer.
- **An uncatchable stop** (section 6) skips `catch`. The fork runs `finally` blocks for a bounded time after a stop;
  SG3 will do the same, and `sg-diff` cannot see it, so it gets its own test. Not in the first slice.
- **Generators.** `yield` copies the frame's registers into a heap object, records the pc, and pops the frame;
  resuming copies them back. The cost is one copy of the frame each way, proportional to its registers. Because calls
  do not use Rust's stack, nothing else has to be saved.
- **Async functions** are generators driven by promise reactions; `await` is a `yield` to the driver. Async
  generators add the request queue.
- **Iterator closing** (`for`-`of` left early, destructuring) uses the `finally` mechanism.

## 6. Budget, stop, counters, debugger

- **The browser must be able to stop any script.** `Loop` and `Call` each take one from a fuel counter kept in a
  local. At zero a cold function reloads it, reads the shared interrupt word (the fork's protocol: 0, a turn id, or
  all-ones) and returns an uncatchable stop if it names this turn. Straight-line code is finite and the verifier
  guarantees every cycle passes a `Loop`, a `Call` or a throw to a later handler, so nothing escapes. With 4096 fuel
  the word is read at least every 4096 back-edges and calls.
- **Natives charge too.** A builtin whose work grows with its input takes fuel in proportion, and checks inside long
  loops. Otherwise one `fill` or one regular expression is unstoppable.
- **Work units** are fuel spent, so they are deterministic and match the fork's meaning (one per back-edge and call).
- **Counters and debugging are a second copy of the loop**, chosen by a constant generic, as the fork does: the
  ordinary loop has no test for either. The counting copy feeds `sg-bench`'s existing `WorkCounters`. The debug copy
  checks breakpoints and stepping before each instruction. Setting a breakpoint sets the fuel to zero, so running code
  changes copies at its next `Loop` or `Call`.
- `debugger;` is an instruction, and is ignored when nothing is attached.

## 7. What SG3 needs from SG2 and SG1

This is a request, not a description of SG2. Names are placeholders; the guarantees are the point.

### 7.1 Shapes (SG2)

```rust
/// Copy, 4 bytes, compared with one integer compare.
pub struct ShapeId(NonZeroU32);

impl ObjectModel {
    /// One load from the object's header. Never allocates.
    fn shape(&self, object: Value) -> ShapeId;
    /// The slot's value; the slot came from a `Lookup` for this object's shape. Never allocates.
    fn load(&self, object: Value, slot: SlotIndex) -> Value;
    /// Includes the write barrier. Never allocates.
    fn store(&self, object: Value, slot: SlotIndex, value: Value);
    /// Stores and moves the object from the shape the site saw to `to`. Allocates only when `grows`.
    fn store_transition(&self, object: Local, to: ShapeId, slot: SlotIndex, value: Local, grows: bool) -> Result<(), OutOfMemory>;

    /// The slow path: full [[Get]] lookup, and what a cache may remember about it.
    fn lookup_get(&self, object: Local, key: PropertyKey) -> Lookup;
    fn lookup_set(&self, object: Local, key: PropertyKey) -> StoreLookup;

    fn is_valid(&self, cell: ValidityCell) -> bool;
    /// The object that holds a prototype hit.
    fn holder(&self, holder: HolderId) -> Value;
}

pub enum Lookup {
    /// A data property in the object itself.
    Own { slot: SlotIndex },
    /// A data property on a prototype. Good while the receiver's shape matches and `cell` is valid.
    Proto { holder: HolderId, slot: SlotIndex, cell: ValidityCell },
    /// An accessor, own or inherited: the call site calls the getter itself.
    Getter { holder: Option<HolderId>, slot: SlotIndex, cell: Option<ValidityCell> },
    /// Nowhere on the chain.
    Absent { cell: ValidityCell },
    /// Proxies, exotic objects, dictionary-mode receivers: always the slow path.
    Uncacheable,
}

pub enum StoreLookup {
    Own { slot: SlotIndex },
    /// Adding a property. `cell` covers setters and read-only properties up the chain.
    Add { to: ShapeId, slot: SlotIndex, cell: ValidityCell, grows: bool },
    Setter { holder: Option<HolderId>, slot: SlotIndex, cell: Option<ValidityCell> },
    Uncacheable,
}
```

Guarantees the caches depend on:

1. **Equal shape means equal answer.** Two objects with one `ShapeId` have the same own keys, slots, attributes,
   prototype, extensibility and kind (ordinary, array, function, exotic). So one compare proves an own hit, and one
   compare plus one valid cell proves a prototype hit, whatever the depth.
2. **A shape never changes in place.** A changed attribute, a changed prototype or a deleted key gives the object a new shape.
3. **Ids are not reused while a cache can hold one.** Either never, or SG2 tells SG3 which ids died after an old-space
   collection and SG3 clears those entries before script runs again. The second is preferred: caches then hold shapes weakly.
4. **A validity cell dies once and for good** when any object on the chain it covers changes in a way that could
   change a lookup: a key added, removed or reconfigured, or a prototype changed. Changing a data property's *value*
   does not kill it: the cache loads the value from the holder's slot.
5. **`SlotIndex` says inline or out of line** without another load, and `Copy`s in at most 4 bytes.
6. **Dictionary mode has a shape id unique to that object**, or answers `Uncacheable`. Prototypes in dictionary mode
   must still give `Proto`, or large class hierarchies never hit.
7. **Primitives**: a string, number, boolean or symbol receiver needs a shape id too (a fixed one per kind), so that
   `"x".charCodeAt` caches like any prototype method.
8. **Elements**: `elements_kind(object)` in one load, and `get_index`/`set_index` with a hole reported as a hole. The
   elements kind may be part of the shape or beside it: SG2's choice, but SG3 must be able to read both without allocating.
9. **Globals**: the global object may be a dictionary. SG3 wants a `GlobalCell` per name (a slot that never moves,
   with a state: missing, mutable, constant), so a global read is one load and one compare.
10. **Keys**: `PropertyKey` is `Copy`, compared by bits, does not change when the collector runs, and says whether it is
   an array index.

OPEN for SG2: whether `HolderId` is a shape-table index or a persistent handle; whether cells are per prototype object
or per (prototype, key).

### 7.2 Heap (SG1)

1. **A register stack the collector scans**: `Heap` owns `[Cell<Value>]` with a `top`; the interpreter borrows windows of
   it and moves `top`. A scavenge rewrites `[0, top)`. #2129's root slots are used only through `Scope`; this is the
   same idea without a `Local` per register.
2. **Allocating from registers**: `alloc` takes no value arguments; the caller stores into the new object from registers afterwards.
3. **Kinds for SG3**: environment (outer environment, then slots), function (code, environment, home object), generator (saved registers).
4. **Code and constants**: a function's string constants are roots owned by its code, not by a scope.

## 8. Inline caches and feedback

**A feedback slot belongs to one instruction** and is named in it. Kinds:

- **Property load and store**: up to four entries of (shape, how to reach the value), then megamorphic. One entry is
  checked in the loop; two to four in a small out-of-line function; megamorphic sites use one shared table keyed by
  (shape, key). A miss does the full lookup and adds an entry. An entry whose cell died is replaced, not counted as another shape.
- **Call**: the one function seen (compared by its code, so closures of one function count as one), or megamorphic, and a count.
- **Arithmetic and compare**: a set of bits for what was seen: double, string, bigint, anything else. **An int32 result
  records nothing**, so the int path has no store (cost: section 2). A site that ran with no bits set saw only int32;
  whether it ran at all follows from the function's counts and the branch counts.
- **Branch and loop counts** are kept per function and per loop, charged with the fuel, and drive tiering later.

What the later tiers get: a stable array per closure family, readable at any instruction index, whose entries only
ever widen (none, one, several, many) except when a dead shape is cleared. It is allocated when the function is
compiled, which is on its first call.

**Counters**: `ic_hits`, `ic_misses` and `ic_by_site` in `sg-bench` keep their names.

## 9. Testing

- Unit tests over assembled text, so the interpreter is tested without the compiler.
- **Differential**: `sg-shell --engine sg` against the fork, over the parity corpus and generated programs, with the
  existing `sg-diff`. A program that needs something not built yet is reported as unsupported and counted apart: it is
  neither a pass nor a difference.
- **A moving stand-in heap** written in safe code, used until SG1 and SG2 land and kept as a test double: every
  allocation can move everything, and a stale value is caught when used. It tests section 4's scanning rules directly.
- Both crates forbid unsafe code, so Miri has nothing of theirs to check; it matters again when the real heap is attached.

## 10. Order of work

1. `sg-bytecode`: instructions, assembler, text form, verifier.
2. Compiler and interpreter for numbers, strings, functions, closures and control flow, behind a heap trait; `sg-diff` running.
3. Exceptions with `finally`; `switch`; error objects.
4. Attach SG1's heap; register scanning under GC stress.
5. Property access and inline caches on SG2's shapes; feedback; `new`, classes, array and object literals.
6. Iteration, destructuring, generators, async, modules, direct `eval`, `with`.

## 11. Open questions

1. Section 7, both parts. 2. Whether `Op` stays at 8 bytes once property instructions exist (they need two registers,
a 16-bit name and a 16-bit slot, which fits). 3. Bytecode for functions not run for a long time: drop and recompile
(needs source text kept, as today). 4. Four polymorphic entries: count the sites on the benchmark set before fixing it.
5. Whether the copied `finally` grace period is one policy shared with the fork or a new one.
