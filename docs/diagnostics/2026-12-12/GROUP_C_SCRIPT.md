# Group C · JavaScript and detached DOM construction

The [cascade control](GROUP_C_CASCADE.md) at `47d7aeb9c` spent about
3.25 seconds generating nodes and building a detached fragment on
elements-script-2x. Both phases finish before the fragment is attached.
Optimizing layout alone leaves that work untouched.

## What changed

The generator alone executed about 76.7 million bytecode instructions.
The leading operations included 8.0 million computed reads, 6.9 million
name reads, 3.5 million length reads and 2.6 million computed writes.
The [Boa patch](../../../third_party/boa_engine/patches/computed-data.md)
handles writes to existing writable data properties on ordinary objects
using the current shape. It also borrows array receivers for reads and
avoids a second walk to a captured variable in a static scope.

The DOM methods now consult the custom element hooks installed by the
first definition. A method saved before registration still runs the
callbacks afterward. Scripts use the existing fresh-script count to
avoid the insertion hook when there are none to start. The host can
rule out frames while inserting an empty element or one containing only
text. Fragments, iframes, potential frame subtrees and insertions with
intervening callbacks keep the frame check.

The host still performs the insert and records it. It skips the ancestor
walk for leaves with no shadow root, checking self-insertion directly.
Single nodes no longer need a temporary vector. No benchmark code,
timers or thresholds in the Census2x suite changed.

## Work saved

Two action files ran the same generator on an empty page, one stopping
after generation and the other also building and counting the fragment.
Subtracting the first run's work counters from the second includes
the count query and the extra action. This measures collector activity,
which excludes native DOM allocations.

| Counter | Control | Candidate | Reduction |
| --- | ---: | ---: | ---: |
| Bytecode instructions | 29,725,594 | 24,592,804 | 17.3% |
| GC allocations | 677,436 | 213,700 | 68.5% |
| GC bytes allocated | 67,882,144 | 22,605,200 | 66.7% |

The bindings cost probe measured 186 instructions and zero GC allocations
per append of a bare element to a fragment after subtracting the empty
loop. The regression test now caps this case at 210 and zero.

## Verification

Run from the repository root with Windows parity builds from
`cargo build --locked --profile parity -p parity-capture`. SHA-1 prefixes
were `3f2057e7` for the control and `f39105a2` for the candidate.

```powershell
node tests/stress/census2x/generate.js --out target/c3-pages
python docs/diagnostics/2026-12-12/scripted_replay.py target/c3-pages target/c4-final.exe target/c5-final.exe
```

The [replay](scripted_replay.py) matched all 31,614 generated elements,
the serialized node array, inserted HTML, initial frame, four edited
frames, action results and final display list. This is a correctness
check, since serialization adds work to the page.

The 33 selected JavaScript tests passed. With concurrent compilation,
the bindings suite failed the animation timestamp and worker syntax
error event tests. A full rerun with four test threads passed 955 tests
including those two and ignored ten. The replay and the tests cover
different paths, including saved methods across custom element
registration, a frame following a text node, closed shadow root cycles,
proxies, setters, getters, frozen objects, eval and captured variables.

```powershell
cargo test --locked --profile parity -p rustkit-js --test computed_data --test work_unit_points --test ic_mono_write_semantics --test ic_exotic_get --test eval_var_per_call --test eval_function_locals --test eval_order --test index_fast_paths --test global_lexical_scope --test float_index_keys --test array_length_shapes --test array_length_reset --test ic_hit_handle --test scope_name_index
cargo test --locked --profile parity -p rustkit-bindings --lib -- --test-threads=4
```

## Census2x quick comparison

Set `STRESS_SUITES` to the generated suite directory and run

```powershell
python tools/stress/run.py --suite census2x --engine hiwave-headless --ab target/c4-final.exe target/c5-final.exe --rounds 2 --out target/c5-verified --load-wait 120 --quick
```

All four runs completed all 12 pages with valid loads, clean clock
checks and zero engine errors. The page set was `5835edd58c1d`, tree
`8190505c377a`. Runs followed control, candidate, candidate, control
order with three iterations per page. Each column reports the median
of the two warm results for that build.

| Page | Control (ms) | Candidate (ms) | Time change |
| --- | ---: | ---: | ---: |
| elements-load-1x | 914.1 | 908.7 | −0.6% |
| elements-load-2x | 1,869.7 | 1,897.7 | +1.5% |
| elements-script-1x | 2,313.6 | 1,591.5 | −31.2% |
| elements-script-2x | 4,723.4 | 3,517.5 | −25.5% |
| svg-inline-load-1x | 437.9 | 431.0 | −1.6% |
| svg-inline-load-2x | 824.1 | 823.9 | 0.0% |
| svg-inline-script-1x | 544.0 | 504.4 | −7.3% |
| svg-inline-script-2x | 1,241.9 | 965.0 | −22.3% |
| svg-use-load-1x | 164.5 | 146.6 | −10.8% |
| svg-use-load-2x | 261.7 | 249.8 | −4.6% |
| svg-use-script-1x | 182.8 | 169.9 | −7.1% |
| svg-use-script-2x | 316.4 | 292.9 | −7.4% |

The geometric mean of the six 2x time ratios fell 10.4%. This is a
local comparison. The quick harness returned no official score.
Scripted HTML 2x saved 1,166 ms and 1,245 ms in the two pairs.
Generation fell from 1,817 to 1,191 ms and detached construction from
1,345 to 774 ms. Together they explain 1,197 ms of the 1,206 ms
median saving. The first candidate run flagged superlinear scaling
at 2.25x. Neither run flagged noise on either 2x HTML page.

HTML load 2x took 72 ms longer in the first pair and 16 ms less in
the second. Both scripted SVG 2x pages improved in both pairs, though
both inline controls and the second use pair had noise flags.

| HTML 2x phase | Load before (ms) | Load after (ms) | Script before (ms) | Script after (ms) |
| --- | ---: | ---: | ---: | ---: |
| Toggle | 431.6 | 451.7 | 501.6 | 480.1 |
| Append | 238.0 | 224.3 | 248.1 | 252.7 |
| Text | 209.0 | 197.1 | 214.4 | 204.7 |
| Removal | 207.8 | 224.1 | 205.4 | 229.5 |
| Scroll | 213.2 | 197.5 | 260.6 | 254.6 |

All ten interaction phases above exceeded budget in every run. Across
the full suite, over-budget counts went from 28 to 27 and 26 to 28.
Windows headless timings cannot establish native macOS frame loss or
input-to-present stalls.

## Next target

The root class toggle still costs 452–480 ms. Trace which descendants
actually change style and how many boxes and display commands get
rebuilt. Use that comparison to narrow invalidation, preserving
inherited styles and checking subsequent edits against the same replay.
Track removal separately because both HTML medians rose.
