# EVAL-FOOTPRINT: what a never-called function costs in Boa

Measurement and plan only. No engine change is in this PR.

## Finding

`function testN() { <2 MB body> }` costs about 61 MB of live heap per evaluation that nothing frees,
against a few KB in V8. Boa compiles every nested function body as soon as its enclosing code is
compiled (`bytecompiler/mod.rs`, `ByteCompiler::function`), and the global `testN` keeps the result alive.

Stage by stage, one evaluation of the 2.0 MB `multi-inspector-code-load` payload wrapped in a function
(counting global allocator; `Script::parse`, `codeblock`, `evaluate`, drop, `boa_gc::force_collect`):

| stage | live heap | after the Script is dropped and a collection runs |
|---|---|---|
| parse (syntax tree) | +66 MB | freed |
| compile (bytecode of about 1,700 nested functions) | +61 MB | kept: 60.8 MB in each of 3 runs |

It is not the interner (a second parse of the same text costs the same) and not a leak (the global
holds it). Source: about 37 KB of live heap per nested function, about 30 bytes per source byte.

## How much of the compiled code ever runs

Counters in a local build (`eval-footprint-fnstats.patch`, measurement only): functions compiled at the
end of `ByteCompiler::finish`, functions entered at least once at `push_frame`. Replay of each site's
recorded HAR through `parity-capture`; JetStream test run alone under `tools/stress/run.py`.

| site | functions compiled | called | called share | bytecode MB | called MB | share of bytes |
|---|---|---|---|---|---|---|
| reddit | 27,359 | 8,190 | 30% | 13.1 | 5.6 | 43% |
| google | 17,350 | 4,093 | 24% | 6.4 | 2.5 | 39% |
| squarespace | 60,731 | 25,173 | 41% | 25.6 | 14.4 | 56% |
| x | 29,261 | 11,368 | 39% | 12.2 | 4.8 | 39% |
| walmart | 56,021 | 15,170 | 27% | 20.5 | 7.1 | 34% |
| github | 25,753 | 5,815 | 23% | 14.6 | 4.7 | 32% |
| cnn | 32,435 | 6,879 | 21% | 13.2 | 3.9 | 30% |
| multi-inspector-code-load | 1,009,173 | 3,172 | 0.3% | 388.0 | 1.9 | 0.5% |

On the seven replayed sites 59% to 79% of compiled functions never run, and 44% to 70% of the bytecode
bytes are for functions that never run. On `multi-inspector-code-load` 99.7% never run.
The counters are cumulative over the whole run (a function compiled by an eval of the same text twice
counts twice) and a page load that settles early stops early; they size the opportunity, they are not
a per-page memory figure.

## Compile versus parse time

| site | parse ms | compile ms | compile share of parse + compile |
|---|---|---|---|
| reddit | 617 | 241 | 28% |
| google | 479 | 184 | 28% |
| squarespace | 2,622 | 867 | 25% |
| walmart | 1,784 | 522 | 23% |
| cnn | 1,262 | 447 | 26% |

Compile is about a quarter of the front-end time, parse about three quarters. Not measured, so do not
read these as the whole picture:

- `parse_ms` is `Script::parse` only. `x` and `github` show 4 to 6 ms, so most of their JavaScript
  reaches the engine another way (module or shared parse, eval); I have not checked which. Their rows
  are left out of this table. `multi-inspector-code-load` is eval-driven, so its 27 ms parse is the same gap.
- `compile_ms` is `Script::codeblock` only.
- On `multi-inspector-code-load` compile is 680 ms of a 93 s run. The lazy change would fix the memory
  of that test, not the 93 s. Where those 93 s go is not measured here.

## What this says about the proposal

The memory case is strong: 44% to 70% of bytecode bytes on the replayed sites, 99.5% on the JetStream test.

The time case is weak, and may be negative. The lazy design that actually saves memory keeps only the
source span and scope information and re-parses a function's text on its first call. Estimate from the
tables above (bytes as the proxy for time, which I have not verified):

- Saved: the compile of never-called functions. Compile is 23% to 28% of parse plus compile, and 44% to
  70% of the bytes never run, so about 10% to 20% of the front-end time.
- Added: a second parse of every function that does run. Parse is 72% to 77% of the front-end time and
  30% to 56% of the bytes run, so about 22% to 43%.

On these numbers the added re-parse is larger than the compile saved. The change as described is a memory
fix that is probably slightly slower to load. A time win needs a cheaper path than a full re-parse (a
pre-parser that skips bodies, which is a larger change), or a cache of the called functions' trees.

## Plan, if it is wanted (tier full, `third_party/boa`)

1. A parser entry that parses one function from a source span with a given strictness and outer scope.
2. In `ByteCompiler::function`, for an eligible nested function, emit a stub code block holding the span
   and the scope handles instead of compiling the body; the syntax tree is dropped after the enclosing
   compile, as today.
3. The first call or construct compiles it once and caches it in the code block.

Kinds to leave eager at first: generators and async functions (their handler setup is compiled with the
body), class constructors and field initialisers, functions containing a direct `eval` or `with`, and
anything whose compile depends on the whole tree (the `arguments` object and mapped-arguments decision
is made from the parsed function, so the stub must carry it).

Correctness points to settle before writing it, each with a test that fails first:

- Early errors stay at parse time: the whole text is still parsed once, so syntax errors are unchanged.
- Annex-B function-in-block hoisting is decided by the enclosing function's compile, so the inner
  function's re-parse must see the same strictness; a test that hoists in a sloppy function and not in
  a strict one.
- `arguments`, closure capture and binding resolution: the outer scope handle used at the first call is
  the one the compile would have used.
- Stack traces and `Function.prototype.toString` need the same span; the stub already holds it.
- A function that throws during its deferred compile reports the same error as today.

## Reproduce

- Heap stages: `crates/rustkit-js/examples/eval_footprint.rs` is not in this PR; the counting allocator
  is the whole of it (a global allocator adding and subtracting `Layout::size`).
- Counters: `git apply eval-footprint-fnstats.patch` to a throwaway checkout, build `parity-capture`,
  run `HIWAVE_FN_STATS=<file> scripts/realsite_har.py replay ...`. The file holds the latest line.
