# Adding a part of the library

A part of the library has a file or submodule in `src/`, named after it. Standard built-ins (`array`, `bigint`,
`boolean`, `console`, `dataview`, `date`, `disposable`, `error`, `function`, `generator`, `intl`, `iterator`, `json`,
`map`, `math`, `number`, `object`, `promise`, `proxy`, `reflect`, `regexp`, `set`, `string`, `symbol`, `typed`,
`weak`) live here, with their registers reserved in `kept` of `crates/sg-vm/src/registers.rs` (two that overlap do not
compile).

## What a part touches

- its file or module in `src/`;
- its file of the same name in `crates/sg-engine/tests/sg_against_boa/`: its lists of programs, and `MUST_STOP`,
  the programs that stop while the part is not built. A program leaves `MUST_STOP` when the part answers it and
  goes into a recorded list;
- its recorded answers, `crates/sg-engine/tests/chrome148/LIST.txt`;
- `src/lib.rs` (its `mod` line, `install` call, and `GLOBALS` entries) and `crates/sg-vm/src/registers.rs` when adding
  a new global or intrinsic register slot.

Built-ins that are not yet built (for example `Temporal`, or optional host-bound APIs such as `WebAssembly` before the
embedder installs `rustkit-wasm`) are marked as not built by `GLOBALS` in `src/lib.rs`, and missing parts of `Intl` by
its `NAMES`.

### Standalone vs browser missing-global policy

- **Standalone SG (`sg-builtins::install`)**: reading an unbuilt standard global or member stops immediately with
  `Halt::Unsupported` so missing coverage is never mistaken for a working answer.
- **Browser host (`rustkit-js`)**: removes unbuilt global markers on `globalThis` (such as optional `WebAssembly` when
  the browser flag is off, or unbuilt `Temporal`) so web feature detection (`typeof X === "undefined"`) behaves like a
  browser without that feature. Removing a marker is never treated as implementing the feature; tests that verify an
  implemented API must assert its actual behavior rather than feature-detection fallback.

## The order of work

1. **Programs first.** Write the programs that show the behaviour, as lists in the part's file under
   `crates/sg-engine/tests/sg_against_boa/`. A program prints with `print`; one program, one realm.
2. **Record Chrome's answers.** `tools/sg/oracle/record.py LIST` runs the list in Chrome for Testing 148.0.7778.216
   and writes `crates/sg-engine/tests/chrome148/LIST.txt`. The expected text is always Chrome's: never the
   specification read alone, another engine, or what this engine prints today.
3. **Commit the list while it is red**, then the code that makes it green.
4. **Show that the list can fail.** Break the new code in one place and see the count of programs that differ; say
   so in the pull request.

## The rules

- **Never a wrong answer.** A program gets Chrome's answer or it stops as unsupported (`Halt::Unsupported`). Where a
  method needs something that is not built, it stops; it does not answer without it.
- **A missing name stays a marker.** `lacking("name")` in a list of members, or `absent(...)`, until the method is
  there. Code may pass over such a marker only where the answer is provably the same as with the real property;
  otherwise the program stops. Programs that must stop are in the part's `MUST_STOP`.
- **Names in V8's order.** A program can list an object's names, so members are given in the order Chrome has them.
- **Error messages** are Chrome's text: pages read them. Where Chrome's message quotes the program's source text,
  which this engine does not keep, the list asks only what kind of error it is.
- **Roots.** A native function takes its arguments as `Local`s and roots what it makes in the `Scope` it is handed.
  `Scope::store` is for passes that only read.
- **Cost.** A loop over program data calls `cx.charge` so that a long one can be stopped.
- No `unsafe`, no new dependency, and nothing outside what a part touches (above). A new method on the store, a
  new class of object or a new instruction is asked for, not added.
- **Our own code.** Chrome is the source of right answers, not of code: a part is written from the measured
  behaviour and the specification. Adapting a piece of another project is asked for first, and comes with its
  licence notice and its entry in the project's list of such pieces, in the same pull request.

## What is there to use

- **Going through an iterable**: `iterator::Iteration`. `open` it, call `step` with a scope of its own for each turn
  until that gives `None`, and give an error that came from anything but the iterator itself (a callback, an entry of
  the wrong kind) to `close`, which returns what to throw. Leaving early without an error is `finish`; `direct` is for a
  value that is the iterator itself. `Object.fromEntries` and `Iterator.concat` close after a step that failed as well,
  and are alone in that: `Object.groupBy`, `Array.from`, `AggregateError`, `Map`, `Set`, `WeakSet`, `Map.groupBy`,
  `Math.sumPrecise`, the typed arrays and `Promise`'s `all`, `race`, `any` and `allSettled` do not in Chrome 148. The
  messages are the ones Chrome's library gives; the language's own (`for`-`of`, spread) are worded differently and
  are the interpreter's.
- **A promise from native code**: `cx.vm().promises()` makes, resolves and rejects one, and waits for one. A thing that
  is to happen later is a job: an object put in the queue with `cx.enqueue`, never a call from where it is settled.
  `queue_call` makes one that calls a function, the host's own ones too.
- **A method that a value may have**: `iterator::method`, the language's `GetMethod`, with Chrome's error for what is
  there and is no function.
- **A message that names a value**: `message::complain(cx, before, value, after)`. It finds the text Chrome shows for
  the value without running the program's code. Where that cannot be told yet (a function's source) the error is
  thrown without its message, and a program that reads the message stops.
  `message::tell` is the same for an error of any kind, and for more than one value.
- **A change that was refused** (read-only, only a getter, not extensible, a fixed `length`): `object::refused_assignment`
  finds what to throw after `Scope::set_as` answered `false`.
- **`number 5 is not a function`**, the other way Chrome names a value: `message::wrong_value`. Which of the two a
  function uses is measured, not guessed.
- **Reading many elements**: `array::elements` has `get_at` and `find_at`, which read a plain one with no property lookup
  (`Scope::element`), and `seek` for a loop that runs none of the program's code. The rules for a row the store lends
  are at `Store::with_elements`.
- **Writing an element**: `Scope::set_as` and what is built on it write a plain one with no property lookup by themselves.
  `Scope::put_element` is for a method that has to know whether that happened, as `push` does.
- **A map or set**: `Scope::table_put` and its neighbours, on an object of class `Map` or `Set`. `table_next` walks it
  with a `Cursor`, which stays right whatever the program does to the entries meanwhile. A key is looked up anew after
  any code of the program has run.
- **A property without running a getter**: `message::nearest` finds it on the object or what it inherits from.

## What runs the tests

`cargo test -p sg-engine --test sg_against_boa` runs every list; `cargo test -p sg-builtins` the crate's own tests.
