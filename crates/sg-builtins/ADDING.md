# Adding a part of the library

Each global of the language has one file in `src/`, named after it. A part that is not built yet has its file
already: an `install` that marks the standard names that are missing, so that a program which reads one stops
instead of being told the name does not exist. Building the part means filling that file. `src/lib.rs` already has
its `mod` line, its `install` call and two registers for it in `kept`; none of them needs to change.

## The order of work

1. **Programs first.** Write the programs that show the behaviour, as a list in a file of its own under
   `crates/sg-engine/tests/sg_against_boa/`, with one `mod` line in that directory's `main.rs`, in alphabetical
   order. A program prints with `print`; one program, one realm.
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
  otherwise the program stops. Programs that must stop go in a list of their own beside the family's others and
  are run by `must_stop`.
- **Names in V8's order.** A program can list an object's names, so members are given in the order Chrome has them.
- **Error messages** are this engine's own wording. Where Chrome's message quotes the program's text, the list
  asks only what kind of error it is.
- **Roots.** A native function takes its arguments as `Local`s and roots what it makes in the `Scope` it is handed.
  `Scope::store` is for passes that only read.
- **Cost.** A loop over program data calls `cx.charge` so that a long one can be stopped.
- No `unsafe`, no new dependency, and nothing outside the part's own files except the one `mod` line of its tests.
  A new method on the store, a new class of object or a new instruction is asked for, not added.

## What runs the tests

`cargo test -p sg-engine --test sg_against_boa` runs every list; `cargo test -p sg-builtins` the crate's own tests.
