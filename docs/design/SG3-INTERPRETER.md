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

`docs/design/sg3-spikes/dispatch.rs` is one file with no dependencies. It runs five small programs (integer
arithmetic in a loop, with and without a fused compare-and-branch; recursive `fib`; a floating-point Mandelbrot
loop; Collatz with a remainder and a branch) through each variant of the loop, on the SG1 value encoding, and checks
that every variant returns the same value.

Linux x86_64, rustc 1.91.0, `--edition 2021 -O -C codegen-units=1`, nothing else running (load about 1). Each variant
ran 11 times, interleaved with the others; the figure is the median, as a multiple of the first row. The slowest run
of a variant was at most 1.07 times its fastest, and more than 1.03 times in 18 of the 75 rows, so differences
under about 5% are not relied on below.

| Variant | arith | arith-unfused | fib | mandel | collatz |
|---|---|---|---|---|---|
| match, window (safe), fuel | 1.00 | 1.00 | 1.00 | 1.00 | 1.00 |
| match, window (safe), no budget | 0.98 | 0.98 | 0.91 | 0.94 | 0.97 |
| match, window (safe), atomic load | 1.02 | 1.05 | 0.91 | 1.03 | 0.99 |
| match, stack[base + r] (safe), fuel | 1.19 | 1.23 | 1.08 | 1.20 | 1.17 |
| match, raw registers and fetch, fuel | 0.94 | 0.94 | 0.87 | 0.87 | 0.95 |
| match, window (safe), calls recurse | 0.92 | 0.92 | 0.82 | 0.94 | 0.94 |
| function table (safe), fuel | 1.60 | 1.55 | 1.66 | 1.59 | 1.84 |
| variable-length bytes (safe), fuel | 1.24 | 1.19 | 1.03 | 1.25 | 1.57 |
| accumulator, match, window, fuel | 1.49 | 1.35 | 1.12 | 1.40 | 1.22 |
| 8 bytes, no feedback | 1.00 | 1.10 | 0.98 | 1.04 | 1.19 |
| 8 bytes, feedback every time | 1.32 | 1.36 | 1.21 | 1.52 | 1.43 |
| 8 bytes, feedback off the int path | 1.17 | 1.26 | 1.10 | 1.19 | 1.31 |
| 8 bytes, the same, frames filled | 1.09 | 1.21 | 1.20 | 1.59 | 1.29 |
| match, typed window, fuel | 0.98 | 1.01 | 0.97 | 0.92 | 1.00 |
| match, typed window, scan mark, fuel | 0.95 | 0.95 | 0.91 | 1.04 | 1.00 |
| ns per instruction, first row | 2.28 | 2.15 | 2.26 | 1.75 | 2.22 |
| accumulator instructions per register instruction | 2.67 | 2.29 | 1.73 | 2.08 | 2.05 |

An earlier run on arm64 under heavy load (in the PR discussion) picks the same winner in each comparison. It differs in two
places, both outside what that run could resolve: it showed the typed window 16% slower on `arith` and 8-byte
instructions 67% slower on `collatz`. Neither is seen here. An arm64 run on an idle machine is still owed.

### 2.2 What it decides

1. **Dispatch is a `match` on an enum.** A table of functions is 1.55 to 1.84 times the time.
2. **Registers, not an accumulator.** The accumulator form runs 1.73 to 2.67 times as many instructions and takes
   1.12 to 1.49 times as long.
3. **A frame is a window of 256 registers**, a reference to a fixed-size array. Indexing `stack[base + r]` is
   1.08 to 1.23 times the time. Unchecked access gives 0.87 to 0.95: at most 13%, which does
   not buy unsafe code in `sg-vm`.
4. **Registers are written through typed setters** (7.2 item 1): 0.92 to 1.01 times the plain window, and
   0.91 to 1.04 with the collector's scan mark raised at each call. No measurable cost, so the sound
   form is the one to build.
5. **Instructions stay at 8 bytes for now**, at a cost: against the 4-byte form, 0.98 to 1.19, the worst on
   `collatz`, the tightest loop. Property instructions need two registers, a 16-bit name and a 16-bit slot, which
   4 bytes cannot hold without extension words; variable-length bytes cost more (1.03 to 1.57). This is a
   number to win back, and open question 2 stays open.
6. **Feedback is written only off the fast path.** Writing it on every arithmetic instruction costs
   1.20 to 1.46 over 8-byte instructions with none; writing it only when the operands are not both
   int32 costs 1.09 to 1.17.
7. **The budget is a fuel counter**: 0.91 to 0.98 without one, so it costs up to 9%, on `fib`. An atomic load
   per back-edge and call measures the same (0.91 to 1.05).
8. **Calls keep an explicit frame stack**, and that has a price: letting a call recurse in Rust is 0.82 to 0.94,
   18% faster on `fib`. The explicit stack stays because generators, deep recursion and the debugger need frames
   that are data (section 4). Filling a new frame with `undefined` costs about 9% on `fib`; the same variant is much
   slower on `mandel`, which makes no calls, and that is not explained.

Rejected without a spike: `become` (explicit tail calls) and computed goto do not exist in stable Rust; inline
assembly would put unsafe code in `sg-vm`. Tail calls through ordinary calls were reported to overflow the stack in an
unoptimised build (PR discussion; not rerun here), so that variant runs only on request
(`./dispatch tail <workload>`). A baseline JIT removes dispatch altogether, so the interpreter should stay simple
rather than chase the last 10%.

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

**Scanning with a moving collector.** The collector scans the register stack and rewrites it: precise, with no stack
maps. A dead register can keep an object alive until its frame returns or reuses it; the compiler reuses temporaries,
so the effect is small. The current environment is an ordinary register, so it is scanned too.

Safety must not depend on the interpreter's bookkeeping, since `sg-heap` promises that safe code cannot reach a stale
pointer. So the stack belongs to `sg-heap`, and one invariant holds inside it: **every word below `high` is a valid
value, and no window reaches above `high`.**

- The loop works through a window of 256 registers starting at the frame's base. Opening one raises `high` to the
  window's end. A `u8` cannot index out of it, so no access is checked.
- A window gives out values (`get`, to test tags and read numbers) but takes only numbers and other immediates back.
  A pointer moves only register to register, or between a register and the heap, inside `sg-heap`.
- A collection rewrites everything below `top`, clears `top..high` to `undefined`, and leaves `high`. `high` is
  lowered only when no window can exist. `top` therefore decides what is kept alive, never what is safe.

A new frame's registers are set to `undefined` because the language's `var`s start that way, not for safety.
Rule for the loop: a value read from a register is not used after anything that can allocate; it is read again.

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

Agreed with the SG1/SG2 side on the pull request that adds this document, except `Registers` (7.2, item 1), whose
timing is being measured. Names are placeholders; the guarantees are the point. In 7.1 an object is always given as a
register or a `Local`, written `Object` here, never as a bare `Value`: a bare value may be stale.

### 7.1 Shapes (SG2)

```rust
/// Copy, 4 bytes, compared with one integer compare.
pub struct ShapeId(NonZeroU32);

impl ObjectModel {
    /// One load from the object's header. Never allocates.
    fn shape(&self, object: Object) -> ShapeId;
    /// Puts the slot's value in a register; the slot came from a `Lookup` for this object's shape. Never allocates.
    fn load(&self, to: Register, object: Object, slot: SlotIndex);
    /// Includes the write barrier. Never allocates.
    fn store(&self, object: Object, slot: SlotIndex, value: Register);
    /// Stores and moves the object from the shape the site saw to `to`. Allocates only when `grows`.
    fn store_transition(&self, object: Object, to: ShapeId, slot: SlotIndex, value: Register, grows: bool) -> Result<(), OutOfMemory>;

    /// The slow path: full [[Get]] lookup, and what a cache may remember about it.
    fn lookup_get(&self, object: Object, key: PropertyKey) -> Lookup;
    fn lookup_set(&self, object: Object, key: PropertyKey) -> StoreLookup;

    fn is_valid(&self, cell: ValidityCell) -> bool;
    /// As `load`, from the prototype a hit is on. `HolderId` indexes a table of prototype records.
    fn load_from(&self, to: Register, holder: HolderId, slot: SlotIndex);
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
3. **Ids are not reused while a cache can hold one.** An old-space collection returns the ids that died, and SG3 clears
   those entries before script runs again, so caches hold shapes weakly. A scavenge never frees a shape.
4. **A validity cell dies once and for good** when any object on the chain it covers changes in a way that could
   change a lookup: a key added, removed or reconfigured, or a prototype changed. Changing a data property's *value*
   does not kill it: the cache loads the value from the holder's slot. There is one cell per prototype object, covering
   it and everything above it; invalidations are counted, and a finer cell is worth its bookkeeping only if they are many.
5. **`SlotIndex` says inline or out of line** without another load, and `Copy`s in at most 4 bytes.
6. **A receiver in dictionary mode** answers `Uncacheable`. A prototype in dictionary mode still gives `Proto` (its values
   are in numbered slots), or large class hierarchies would never hit.
7. **Primitives**: a string, number, boolean or symbol receiver needs a shape id too (a fixed one per kind), so that
   `"x".charCodeAt` caches like any prototype method.
8. **Elements**: `elements_kind(object)` in one load, and `get_index`/`set_index` with a hole reported as a hole. The
   elements kind is beside the shape id in the same header word, so one load gives both.
9. **Globals**: the global object may be a dictionary. SG3 wants a `GlobalCell` per name (a slot that never moves,
   with a state: missing, mutable, constant), so a global read is one load and one compare. It is a persistent root:
   the slot stays put, what it points at may move.
10. **Keys**: `PropertyKey` is `Copy`, compared by bits, does not change when the collector runs, and says whether it is
   an array index.

### 7.2 Heap (SG1)

1. **`Registers`**: the stack of section 4, with windows that offer `get`; setters for int32, double, bool, `undefined`,
   `null` and the hole; `copy` within a window and out to the caller's; checked access to far registers; filling a
   range with `undefined`; and moving a value between a register and a persistent root or the pending exception.
   Decided: built this way (section 2.2 item 4).
2. **Heap operations name registers**: `load(to, object, slot)`, `store(object, slot, value)`, `alloc(to, kind, slots)`.
3. **Kinds for SG3**: environment (outer environment, then slots), function (code index, environment, `this` of an arrow,
   home object), suspended generator (saved registers). All their slots are ordinary values.
4. **Persistent roots** that free themselves with their owner, for a loaded function's string constants.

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

1. `Registers` (7.2): settled, see 2.2. 2. Whether `Op` stays at 8 bytes once property instructions exist (they need two registers,
a 16-bit name and a 16-bit slot, which fits). 3. Bytecode for functions not run for a long time: drop and recompile
(needs source text kept, as today). 4. Four polymorphic entries: count the sites on the benchmark set before fixing it.
5. Whether the copied `finally` grace period is one policy shared with the fork or a new one.
