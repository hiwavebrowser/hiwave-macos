# Group C · Reuse single-line text commands

The control is [Group C text](GROUP_C_TEXT.md) at `b30786204`.
Two instrumented replays on Windows attributed about 20–23 ms per
warm display list to text, 22–23 ms to the remaining traversal and paint,
and 1–2 ms to resource expansion. The timing probes were removed before
comparing builds.

## What the painter can skip

The presenter can still own the previous list. The next list reads it
without changing it and releases the reference before publication.
For a matching single line the painter clones the text command, sharing
the immutable glyph run, and updates position, colour and smoothing.
This saves measurement, baseline computation and line-cache lookups.
The list still copies the strings and per-character vectors.

The first source node locates a candidate in the next 32 recorded lines.
The match checks actual text, font, line height, glyph run identity and
the thread's web font generation. A new line can miss without advancing
the lookup. Large deletions can put the next match beyond the search
window, in which case the painter emits fresh commands. The index holds
at most 65,536 entries per list, about 2.5 MiB on 64-bit targets.
Resource expansion updates indices as it emits the final commands.

Wrapped, transformed, justified, decorated and spaced text, non-normal
font stretch, gradient text and ellipsis retain the general path. Selection,
a text caret, the paint probe and text memo verification disable reuse
for the list. An ordinary single fragment may reuse a command when it
still contains the complete source text.

Separately, when an enclosing stacking context has already taken all the
positioned children and nested contexts, the remaining in-flow children
paint directly in document order if there are no floats. Hit testing can
build the full order when needed.

## Focused replay

Four alternating pairs repeated the [five-frame replay](GROUP_B_APPEND.md)
on elements-load-2x. The initial frame and the four edited frames, final
display list, script values and action statuses matched across all eight
runs. A separate diagnostic run counted reused commands with
`RUST_LOG=rustkit_layout::retained_text=debug`.

| Display list | Control median (ms) | Candidate median (ms) | Reused / recorded |
| --- | ---: | ---: | ---: |
| Initial | 73.60 | 61.40 | 0 / 18,801 |
| Toggle | 55.45 | 28.75 | 18,801 / 18,801 |
| Append | 50.80 | 39.60 | 18,801 / 18,801 |
| Text | 49.10 | 28.20 | 18,705 / 18,802 |
| Removal | 52.35 | 30.75 | 18,116 / 18,785 |

Summing the four edited display lists within each replay gives
196.2–241.2 ms for the control and 117.1–143.1 ms for the candidate.
The median fell from 210.50 to 133.75 ms, a 36.5% reduction.
Host load varied. The median total initial relayout rose from 509.75 to
570.30 ms even as the display list stage got faster. The style and box
build alone rose from 250.6 to 291.8 ms in those runs.

Four more alternating pairs after the suite runs matched all frames,
the final list and script results again. The median sum for the four
display lists fell from 250.40 to 138.15 ms (44.8%). Summing the full
relayout spans for the same four edits, the first set fell from 698.00
to 585.95 ms and the repeat from 756.45 to 584.65 ms. These spans
exclude work in the script's forced geometry reads and do not measure
input-to-present latency.

### Reproducing the replay

Use the two builds described below. Strip the generated harness so the
[actions](elements-2x-actions.json) drive the edits and force geometry
reads. Run from the checkout root in PowerShell.

```powershell
node tests/stress/census2x/generate.js --out target/c3-pages
@'
from pathlib import Path
import re
page = Path("target/c3-pages/elements-load-2x.html").read_text(encoding="utf-8")
page = re.sub(r"<script\b[^>]*>.*?</script>", "", page, flags=re.S)
Path("target/c3-input.html").write_text(page, encoding="utf-8")
'@ | python -
$env:RUST_LOG = 'rustkit_engine=info'
foreach ($version in 'c2-final','c3-final') {
    $out = "target/$version-replay"
    New-Item -ItemType Directory -Force $out | Out-Null
    & "target/$version.exe" --html-file target/c3-input.html --actions docs/diagnostics/2026-12-12/elements-2x-actions.json --actions-out-dir $out --dump-display-list "$out/list.json" *> "$out/log"
    if ($LASTEXITCODE -ne 0) { throw "Replay failed for $version" }
}
```

Compare the SHA-256 hashes of each corresponding PPM and `list.json`,
and the action statuses and values in the last line of each log. The
five `relayout cause=` lines include `display_list_ms` and `took_ms`.
Reverse the binary order on even rounds and save each pair separately.

## Census2x quick comparison

Build both versions with `cargo build --locked --profile parity -p parity-capture`.
Save the executables separately and set `STRESS_SUITES` to the generated
suite directory. The SHA-1 prefixes were `f4e79b5d` and `a33fbc6e`.

```powershell
python tools/stress/run.py --suite census2x --engine hiwave-headless --ab target/c2-final.exe target/c3-final.exe --rounds 2 --out target/c3-verified --load-wait 120 --quick
```

All four runs passed load and clock checks and completed 12/12 pages
with zero engine errors on page set `5835edd58c1d`, tree `8190505c377a`.
The quick run uses three iterations per page. The table compares medians
of the warm results from two runs of each binary.

| Page | Control (ms) | Candidate (ms) | Time change |
| --- | ---: | ---: | ---: |
| elements-load-1x | 994.45 | 924.48 | −7.0% |
| elements-script-1x | 2,186.58 | 2,290.30 | +4.7% |
| elements-load-2x | 1,942.30 | 1,996.88 | +2.8% |
| elements-script-2x | 4,546.03 | 4,943.20 | +8.7% |
| svg-inline-load-2x | 810.08 | 821.38 | +1.4% |
| svg-inline-script-2x | 1,163.83 | 1,194.83 | +2.7% |
| svg-use-load-2x | 248.95 | 250.35 | +0.6% |
| svg-use-script-2x | 300.03 | 312.00 | +4.0% |

The geometric mean of the six 2x time ratios rose 3.3%. Over-budget
phase counts were 29 and 26 for the control and 27 and 27 for the
candidate. Every run had noisy pages. Neither 2x elements page was
flagged as noisy. Both remained over budget for all four mutations
and scroll. The cost of generating nodes and constructing the detached
fragment on elements-script-2x rose from 2,970 to 3,290 ms. That
accounts for 320 ms of the 397 ms increase, before the new nodes were
attached to the page. These runs do not isolate the cause.

### HTML-only repeat

Adding `--only elements-load-2x --only elements-script-2x` and changing
the output directory to `target/c3-html` gave two more alternating pairs.
All four runs passed the load and clock checks with zero engine errors.
One control page was flagged as noisy.

| Page | Control (ms) | Candidate (ms) | Time change |
| --- | ---: | ---: | ---: |
| elements-load-2x | 2,002.40 | 1,901.73 | −5.0% |
| elements-script-2x | 4,681.60 | 4,634.83 | −1.0% |

All ten mutation and scroll phases remained over budget. Detached
fragment construction again took longer (1,311 to 1,425 ms). These
two pages changed direction between comparisons, so the replay supports
a display-list improvement while the overall suite result remains
inconclusive. Recheck the suite on a stable host before merging.

For edit latency, prioritize the first root class change. In the repeat
it took 388.4 ms of relayout, including 246.65 ms building styles and
boxes and 27.25 ms building the display list (per-stage medians).
The engine reported no retained tree for this first edit. Investigate
how to identify affected elements against the published styles without
copying the entire tree on load. Profile detached DOM construction
separately for scripted page throughput.

## Regression checks

The layout suite passed 1,022 tests with 15 ignored. The sole failure
was the same Windows kerning assertion as the control in
`a_run_longer_than_core_text_kerns_is_shaped_whole` (6.2651367 against
7.2299805). All three new tests passed. They cover reuse after a resource
expands, changed text and font inputs, position and colour, selection,
caret, lifted boxes and hit testing. The selected headless engine tests
passed 322 with three ignored. With `RUSTKIT_TEXT_PASS_MEMO=verify`
the command shortcut was disabled and the replay still matched the
control frames and display list. Native macOS frame loss remains unmeasured.
