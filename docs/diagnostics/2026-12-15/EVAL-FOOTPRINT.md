# EVAL-FOOTPRINT: what a never-called function costs in Boa

Measurement and plan only. No engine change is in this PR.

## Finding

`function testN() { <2 MB body> }` costs about 61 MB of live heap per evaluation that nothing frees,
against an expected few KB in V8 (an expectation about lazy compilation, not measured here; the only
Chrome figure I have is the whole-browser peak for the test, 318 MB, not a per-function cost). Boa compiles every nested function body as soon as its enclosing code is
compiled (`bytecompiler/mod.rs`, `ByteCompiler::function`), and the global `testN` keeps the result alive.

Stage by stage, one evaluation of the 2.0 MB `multi-inspector-code-load` payload wrapped in a function
(counting global allocator; `Script::parse`, `codeblock`, `evaluate`, drop, `boa_gc::force_collect`):

| stage | live heap | after the Script is dropped and a collection runs |
|---|---|---|
| parse (syntax tree) | +66 MB | freed |
| compile (bytecode of 8,253 functions, counted) | +61 MB | kept: 60.8 MB in each of 3 runs |

It is not the interner (a second parse of the same text costs the same) and not a leak (the global
holds it). That is about 7.7 KB of live heap per compiled function (60.8 MiB over 8,253 functions: 11,814 compiled
with one eval of the payload minus 3,561 compiled by the page without it) and about 30 bytes per source byte.
An earlier version of this note divided by about 1,700, a count of `function` and `=>` tokens that misses
methods and shorthand members; that gave 37 KB and was wrong. The payload here is the 2,119,392-byte file
I fetched (448,007 bytes gzipped); #1924's JS-HEAP-GROWTH.md calls the payload 1.3 MB, a figure I have
not reconciled with this file.

## How much of the compiled code ever runs

`bytecode MB` below is the length of the bytecode only. It is not the memory a function keeps: on
`multi-inspector-code-load` it is about 385 bytes per function (3.18 MB / 8,253 for one eval), against about
7.7 KB retained per function in the heap stage, so bytecode is roughly 5% of what the compile keeps (constants,
scopes, the source map, the `Gc` objects and their inline caches are the rest, and are not counted).
The function count is the better proxy for retained memory, and is the one the conclusion uses.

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
- The 680 ms of compile counted for `multi-inspector-code-load` is the non-eval path only. Its eval parse
  and compile are timed in the next section: 75 s of the 93 s, so for that test the front end is the run.

## Where the 93 s of `multi-inspector-code-load` go

Counters added around the eval path (`builtins/eval`, `parse_eval` and the compile that follows) and around
`Collector::collect`, one run alone, nightly flags, develop fa798a8a8 plus the patch (score 6.26, wall
93.6 s; the wall time is report-only):

| | count | time |
|---|---|---|
| eval parse | 120 evals, 485 MB of UTF-16 source | 32.8 s |
| eval compile | the same 120 | 42.3 s |
| garbage collection | 9 collections | 2.9 s |
| everything else (script execution, the test's own work, DOM, harness) | | about 15.6 s, by subtraction (see below) |

So about 80% of the run is the front end of eval: 75 s of 93.6 s. One eval of the payload alone, in a page
with nothing else, takes 283 ms to parse and 244 ms to compile, so the 120 evals would be about 63 s on
their own; the run spent 75 s, about 12 s more, and I have not separated that gap (a larger heap, the
collections, or the run's other load). Garbage collection is 3%, so collecting earlier is not the lever.

Two cautions on these figures. A collection that triggers inside an eval's parse or compile is counted in
both the GC row and that eval row, so the 15.6 s remainder is understated by up to 2.9 s. And 120 evals at
61 MB each would be 7.3 GB if every one stayed live, against the 2.6 GB resident plateau of the solo run
(`JS-HEAP-GROWTH.md`): so the test does not keep all 120 alive at once, or freed memory is reused, or both. I
have not separated those; the 61 MB figure is per eval whose function stays referenced.

Here compile is 56% of the eval front end, against 23% to 28% on the board sites, and only 0.3% of the
compiled functions ever run. For this test the lazy design pays on time as well as memory: the compile of
the never-called functions is up to about 42 s of 93 s, and the re-parse it would add is for the 0.3% that run.
Treat that as an upper bound, not a prediction: the stub still costs something per function and the first
call of the 3,172 that run compiles then.

## How much of the parse a body-skipping pre-parser could avoid

Method: a timer around the parser's token-buffer fill (`BufferedLexer::fill`: all lexer work, including
interning identifiers and strings) against the eval parse that contains it. Each file is fetched by XHR and
indirectly eval'd in an otherwise empty page; the same page with no eval gives the baseline fill time, which is
subtracted. Three runs each for the three big files; the others one run.

| file | source MB | eval parse ms | lexing ms | lexing share of parse | tokens (thousand) |
|---|---|---|---|---|---|
| multi-inspector payload | 2.00 | 292 / 293 / 306 | 124 / 125 / 129 | 42% | 523 |
| squarespace main bundle | 2.55 | 527 / 526 / 529 | 188 / 187 / 190 | 36% | 944 |
| walmart main bundle | 3.00 | 624 / 633 / 635 | 238 / 243 / 241 | 38% | 1,176 |
| reddit recaptcha | 0.80 | 324 | 53 | 16% | 536 |
| walmart second bundle | 0.60 | 133 | 19 | 14% | 248 |
| squarespace second | 0.95 | 190 | 142 | 74% | 908 |

The reddit concat chunk file failed to parse at once (0 ms) and is excluded. The small files are noisy: the
baseline subtraction is large against them, and the squarespace second file's 908 thousand tokens for 0.95 MB
says it is not ordinary code. The three big files agree to a few percent across runs and are the ones to read.

What it says:

- Lexing is 36% to 42% of parse on the big bundles. Any pre-parser pays it, since a function body cannot be
  skipped without tokenizing it (a `/` is a regex or a divide, and a template or string can hold a brace).
- Early errors rule out a plain brace-matching skipper. A syntax error in a never-called function must still
  be reported when the script is parsed, so a skipper has to validate the grammar. It can drop the syntax tree
  and some of the interning; it cannot drop the lexing or the grammar check. The grammar-check share is not
  measured here, so the saving is bounded, not predicted.
- Upper bound on parse avoided: (1 minus the lexing share) times the share of source in never-called
  bodies. For the payload that is at most 58% of 292 ms, about 170 ms per eval and about 20 s of the 32.8 s
  over 120 evals. For the board sites, with 44% to 70% of bytes never run and 36% to 38% lexing, at most 27% to
  43% of parse. If the validating pass costs half of the non-lexing work, halve those.
- Together with the lazy stub on this test: the 75 s eval front end loses up to about 42 s of compile, and up
  to about 20 s of parse. That would leave roughly 13 s to 33 s of the 75 s. An upper bound on the saving, not a
  prediction.

Cautions: the timer adds two clock reads per token fill (523 thousand fills on the payload); the payload
wrapped in a function parsed in 283 ms without the lexing timer and the bare payload in 292 ms with it: different
inputs, so that is not a clean overhead measure, only a sign that it is small (at most a few percent); it is not
zero in the lexing figure. A bare eval of the payload compiled in 127 ms here against 244 ms when it was wrapped
in a function earlier; I have not explained the difference.

## What this says about the proposal

The memory case is strong if the stub keeps almost nothing: 59% to 79% of functions never run on the
replayed sites (function count, the proxy for retained memory), and 99.7% on the JetStream test. The
bytecode-byte shares (44% to 70%) are a weaker proxy and are not used for the conclusion. The saving is
the retained memory of the never-called functions minus whatever the stub keeps, and minus the source text,
which must stay alive for every stub.

The time case is weak, and may be negative. The lazy design that actually saves memory keeps only the
source span and scope information and re-parses a function's text on its first call. Estimate from the
tables above (bytes as the proxy for time, which I have not verified):

- Saved: the compile of never-called functions. Compile is 23% to 28% of parse plus compile, and 44% to
  70% of the bytes never run, so about 10% to 20% of the front-end time.
- Added: a second parse of every function that does run. Parse is 72% to 77% of the front-end time and
  30% to 56% of the bytes run, so about 22% to 43%.

On these numbers the added re-parse is larger than the compile saved on a page load. As described, the
change is a memory fix that is probably slightly slower to load a typical page, and a clear win on a
workload like the JetStream test, where almost nothing that is compiled runs (see above). A time win needs a cheaper path than a full re-parse (a
pre-parser that skips bodies, which is a larger change), or a cache of the called functions' trees.

## Plan, if it is wanted (tier full, `third_party/boa`)

1. A parser entry that parses one function from a source span with a given strictness and outer scope.
2. In `ByteCompiler::function`, for an eligible nested function, emit a stub code block instead of
   compiling the body; the syntax tree is dropped after the enclosing compile, as today. The stub keeps
   exactly: the source span, strictness, the name, the parameter count (`length`), the kind flags, and the
   compile-time variable and lexical scope handles. It keeps no constants, no bytecode, no source map and
   no inline caches until the first call. Whether the scope handles themselves are large is not measured.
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
- Arrow functions, and methods that use `super` or `new.target` or capture `this`, resolve those through
  the enclosing function's environment; the deferred compile must rebuild the same home object and `this`
  binding. Leave these eager until a test shows they work.
- The re-parse interns into the same interner, so `Sym`s match the outer compile.
- The source text must stay alive for as long as any stub does; count it in the saving.

## Reproduce

- Heap stages: `crates/rustkit-js/examples/eval_footprint.rs` is not in this PR; the counting allocator
  is the whole of it (a global allocator adding and subtracting `Layout::size`).
- Counters: `git apply eval-footprint-fnstats.patch` to a throwaway checkout (it adds
  `third_party/boa_engine/src/fnstats.rs`; checked with `git apply --check` on a clean tree and
  `cargo check -p parity-capture`), build `parity-capture`,
  run `HIWAVE_FN_STATS=<file> scripts/realsite_har.py replay ...`. The file holds the latest line.
