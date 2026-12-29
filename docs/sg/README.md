# sg: the in-tree JavaScript engine track

`sg-*` crates hold a JavaScript engine written for this tree, developed in segments next to the Boa fork. The fork stays: it is the
reference every sg result is compared with, and the engine pages run on until sg passes the same gates.

| crate | segment | holds |
|---|---|---|
| `sg-engine-api` | SG0 | the engine interface (`Engine`, `Outcome`, `End`) and its contract; a leaf crate with no dependencies |
| `sg-engine` | SG0 | the shell that differential tests run through, and the Boa fork's engine; re-exports the interface |
| `sg-bench` | SG0 | the benchmark driver and its counters |
| `sg-value` | SG1 | the value representation |
| `sg-heap` | SG1 | the managed heap (the only crate besides the later executable-memory module that may use `unsafe`) |
| `sg-object` | SG2 | shapes, elements kinds, property storage |
| `sg-bytecode` | SG3 | the instruction set and its compiler |
| `sg-vm` | SG3 | the interpreter, feedback and inline caches |
| `sg-bigint` | SG4 | BigInt arithmetic; a leaf crate with no dependencies |
| `sg-regexp` | SG4 | the syntax of regular expressions with Chrome's messages, and the way to the vendored matcher |
| `sg-builtins` | SG4 | the built-in objects |

Rules for every sg change: counters decide and wall-clock only reports (opcodes, cache hits, allocations, collected bytes); results of
the fork are the reference; conformance never drops; `unsafe` stays in `sg-heap` and the executable-memory module, each use with a
`SAFETY` comment.

## The engine contract (`sg-engine-api`)

The full text is the header of `crates/sg-engine-api/src/lib.rs`; in short:

- A program is source text run by an indirect `eval` in a fresh global (top-level `var` and functions are global; `let`/`const` stay local to the program).
- It prints with `print(...args)`: each argument through `String`, joined by one space, one entry per call, kept exactly (an empty entry stays, an embedded newline stays); lone surrogates become U+FFFD.
- The end is decided by the synchronous run: normal, or an exception escaped, recorded as its `name` (`Uncaught` when the thrown value is not an object with a string `name`, or reading `name` throws). Messages are never compared.
- Promise jobs then run to completion and what they print counts; a job cannot change the end (unhandled rejections and exceptions inside jobs are ignored). There are no timers.
- One engine is one run (`Engine::run` takes `self`).
- The rendered result is the entries, then `# ok` or `# throw <Name>`.

```
cargo run -p sg-engine --bin sg-shell -- program.js          # the Boa fork
node tools/sg/node_shell.js program.js                         # the V8 oracle, same contract
```
