# sg: the in-tree JavaScript engine track

`sg-*` crates hold a JavaScript engine written for this tree, developed in segments next to the Boa fork. The fork stays: it is the
reference every sg result is compared with, and the engine pages run on until sg passes the same gates.

| crate | segment | holds |
|---|---|---|
| `sg-engine` | SG0 | the engine interface and the shell that differential tests run through |
| `sg-bench` | SG0 | the benchmark driver and its counters |
| `sg-value` | SG1 | the value representation |
| `sg-heap` | SG1 | the managed heap (the only crate besides the later executable-memory module that may use `unsafe`) |
| `sg-object` | SG2 | shapes, elements kinds, property storage |
| `sg-bytecode` | SG3 | the instruction set and its compiler |
| `sg-vm` | SG3 | the interpreter, feedback and inline caches |
| `sg-builtins` | SG4 | the built-in objects |

Rules for every sg change: counters decide and wall-clock only reports (opcodes, cache hits, allocations, collected bytes); results of
the fork are the reference; conformance never drops; `unsafe` stays in `sg-heap` and the executable-memory module, each use with a
`SAFETY` comment.

## The engine contract (`sg-engine`)

A program is source text run by an indirect `eval` in a fresh global (top-level `var` and functions are global; `let`/`const` stay local to the program). It prints with `print(...args)` (each argument through `String`, joined by one space,
one line per call); it ends normally or an exception escapes it. The rendered result is the print lines then `# ok` or
`# throw <Name>`, where `<Name>` is the exception's `name` (`Uncaught` when the thrown value is not an object with a string
`name`). Messages are never compared.

```
cargo run -p sg-engine --bin sg-shell -- program.js          # the Boa fork
node tools/sg/node_shell.js program.js                         # the V8 oracle, same contract
```
