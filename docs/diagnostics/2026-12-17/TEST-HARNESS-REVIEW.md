# TEST-HARNESS-REVIEW: what runs, how often, what it caught, and a new cadence

2026-12-17. Diagnosis only: nothing here changes a gate. Each change below is a separate PR after the lead approves it.

## Sources

- The gate's own timing: `timing.jsonl` and `times.txt` of the batch runs on aftermath, batch 200 to batch 242
  (2026-12-09 to 12-17, 43 run dirs; resumed runs counted once, last attempt per stage). Read-only.
- Gate RED / NOTE-JUDGE lines in those `times.txt` files, and the result comments on the 160 batch PRs opened since
  2026-11-20 (`gh pr view`).
- `scripts/gate/stages.py`, `lanes.py`, `config.py`, `rs_pair.py`, `.github/workflows/*.yml`, `docs/GATES.md`,
  `tools/stress/README.md`, `CLAUDE.md` (the batch gate and rules 3, 11), and the receipted copies of aftermath's
  `periodic.sh`, the c2x trigger and the c2x job.
- GitHub Actions job times for batch 242's PR run and the develop push after it.

"Caught" below means a RED or a NOTE-JUDGE that was judged a real regression in the code under test. Config errors,
tool bugs, flakes and live-site variance are counted separately.

## 1. What runs today

### Per PR (GitHub Actions, every push to a PR)

| Job | Where | Wall | Runs |
|---|---|---|---|
| f1-test-compile (`cargo test --workspace --no-run`) | aftermath self-hosted runner | ~2 min | every PR |
| script-guards (`pytest scripts/tests` + per-file guards) | ubuntu, GitHub-hosted | ~6.5 min | every PR |
| selector-key | ubuntu | 25 s | every PR |
| baseline-audit, r1-label | ubuntu | < 1 min | every PR |

### Per batch PR (the same workflow, `batch/*` branches only)

| Job | Where | Wall (batch 242) |
|---|---|---|
| unit-suites (rustkit-layout, rustkit-engine `--lib`) | aftermath runner | 2.3 min |
| render-suites (rustkit-renderer, rustkit-image, rustkit-viewhost `--lib`) | aftermath runner | 1.3 min |
| capture-suites (parity-capture) | aftermath runner | 2.3 min |
| pr-swarm x2 + pr-aggregate (the 26-case parity campaign) | aftermath runner / ubuntu | 17.5 + 2 + 0.6 min |
| js-suites (rustkit-js, rustkit-bindings) | ubuntu | 19 min |
| vendored-suites (`third_party/*` upstream tests) | ubuntu | 1.5 min |

### Per landing on develop

| Job | Where | Wall |
|---|---|---|
| Develop Compile (`--no-run`, then lib tests of 7 crates and `rustkit-js --tests`) | aftermath runner | ~8 min |
| c2x job (census2x quick on the new develop head) | aftermath serial queue | ~13 min (3 passes) |

### The batch gate on aftermath (per batch; ~5 batches a day in the window)

Measured, median over the run dirs (seconds; p90 and max where they matter). Since batch 221 the gate runs in three
lanes (crates, captures, test262) and the Linux offload is off.

| Stage | Lane | Median | p90 | Max | Notes |
|---|---|---|---|---|---|
| merge (gate 0 + test builds per member) | before lanes | 684 | 1724 | 2408 | grows with member count |
| members (named tests) | before lanes | 0 | 69 | 262 | |
| headless (rustkit-engine `--features headless --lib`) | crates | 1124 | 1160 | 1203 | the single longest stage |
| r1 (computed-read r1 cases) | crates | 17 | 19 | 26 | |
| enginelib (rustkit-engine `--lib`, shipping config) | crates | 85 | 105 | 109 | |
| app1 / app2 / app3 (hiwave-app x3) | crates | 58 / 38 / 38 | | | |
| pcpar, js, bindings, renderer, cssparser, 10 more crates | crates | 101, 88, 36, 33, 15, < 7 each | | | |
| scripts (pytest scripts/tests 1127, stress 120, site_ab 18) | crates | 255 | 501 | 1666 | |
| builds (release, test-hooks) | crates | 160 | 187 | 278 | |
| campaign (26 cases, base once, head x3) | captures | 35 | 40 | 84 | |
| board (42 rows, both arms) | captures | 147 | 189 | 1886 | |
| A/B (19 sites, A,B,A,B) | captures | 647 | 736 | 852 | |
| anim (3 fixtures) | captures | 122 | 122 | 122 | |
| WPT Tier-1 (349) | captures | 55 | 58 | 62 | |
| test262 (base + head) | test262 | 182 | 235 | 264 | |
| test262-build | before lanes | 73 | 84 | 94 | |
| counts | after lanes | 0 | | | |
| realwindow | after lanes | 120 (SMOKE) / ~515 (full 605, one pass) | 519 | 604 | full set used on most batches since 12-12 |
| RS-PAIR (20 live sites, both arms, after GATE DONE) | after gate | 1080 | 1288 | 1388 | not a gate.py stage; the job wrapper runs it |

Lane totals since batch 221: crates 1958-2401 s, captures 967-1221 s, test262 171-235 s. **The crates lane is the
critical path by about 1,000 s, and the headless engine suite alone is 1,124 s of it.** A clean full batch is about
60 min of gate plus 18 min of RS-PAIR.

### Periodic and nightly (aftermath serial queue, behind any gate)

| Job | When | What |
|---|---|---|
| periodic.sh `periodic` | 10:00, 18:00 ET, only if develop moved | MotionMark headless 3 interleaved pairs + JetStream (WSL and float-mm skipped, 30 min cap), head vs the last periodic's binary |
| periodic.sh `nightly` | 02:00 ET, always | the above + Speedometer x5, MotionMark headed, the full real window x2, one same-binary control run per suite |
| c2x job | every develop move; every 3 h idle; on request (A/B) | census2x quick, 3 passes; Chrome reference once a day per page set |
| Ladybird | weekly, Sundays from 03:00 | census2x quick + one MotionMark (STRESS-LADYBIRD-ARM, #1999) |
| GitHub nightly-swarm | daily 11:00 UTC | the parity campaign on develop |
| GitHub parity-metrics | weekly, Monday 04:00 UTC | the campaign again, plus the metrics history commit |
| DISK-SWEEP | every 6 h (launchd) | cleanup, not a test |

## 2. What each suite caught (2026-11-20 to 12-17)

| Suite | Real catches | Not real (flake, config, tool, live variance) | Covered elsewhere? |
|---|---|---|---|
| merge / gate 0 / test builds | #1822 non-headless build E0433 (12-10); #1958 seven new warnings (12-16) | config errors (203, 210), transient fetch (212) | no: the only merged-tree compile of every member |
| members | #1835 vs #1840 interaction in `svg_use_box_tests` (12-10) | count/config errors (175, 177, 202, 207) | no |
| crate suites | bindings `canvas_shim_opcodes`, #1817 (12-10); bindings `idle_turn_retention`, #1971 (12-17); engine runaway-microtask test (12-03) | renderer wall-clock ratio under load (182), MSE timing under load (202) | partly: per-crate CI jobs on the batch PR run a subset |
| app x3 | none found in the window | none | x1 would still run every test |
| scripts (pytest) | none found in the window | 147: a helper collected as a test (tool) | yes: CI script-guards runs the same `pytest scripts/tests` on every PR |
| campaign | none (0 movers every batch) | | yes, three times: batch CI pr-swarm, GitHub nightly-swarm, weekly parity-metrics |
| board | none (NOTE-JUDGE only on intended UI changes, 217) | | only absolute-pixel check on our own pages |
| A/B | microsoft moved 60% by #1715 (12-06) | live variants (230 wikipedia/instagram), cut-short NOTE-JUDGEs | no |
| anim | none (added 12-06) | NOTE-JUDGEs 239 (final frame differs) | no: the only stage where a CSS animation runs |
| WPT | #1729 position-absolute-in-inline-009 (12-07); #1611 accepted move (12-03); 206 away-only moves (12-10) | runner rc 128 (240) | no |
| test262 | #1681 annexB RegExp compile (12-05) | 0-file run (tool, 11-30) | no |
| real window, SMOKE | #1842 app panicked at startup, 0/32 (12-10) | INVALID seat states (226, 228, 236) | no; and it is a hard rule |
| real window, full 605 | none: one FAIL judged by hand (224, tab shortcut) | | the nightly runs the full set x2 |
| RS-PAIR | **none**: RED on 9 of about 40 runs (217, 221, 222, 223, 230, 234, 236, 240, 242), every one judged a cut, live variance or a Chrome-side change, each needing a 3+3 or 6+6 live recheck | | mostly: A/B loads the same sites (top-20, 19 of them) both arms |
| batch-PR CI suites | none found that the gate did not also catch | | yes: the gate runs every one of them except rustkit-image and rustkit-viewhost |
| Develop Compile tests | none: the landed tree equals the gated tree (verified at landing) | | yes: the gate ran them on the same tree |

## 3. Proposed cadence

### Per PR (fast, correctness-critical): unchanged

f1-test-compile, script-guards, selector-key, baseline-audit, r1-label. About 7 min wall, mostly on ubuntu.

### Per batch (the aftermath gate)

Keep, because each caught a real regression in the window or guards something nothing else covers:
merge (gate 0 + test builds), members, every crate suite (headless, r1, enginelib, bindings, js, layout, ...),
scripts, builds, counts, campaign (cheap; the only pixel check in a light batch), board, A/B (replay-first),
anim (until the suite review near 12-22), WPT, test262, **SMOKE + app startup for every batch with an app or
engine member**. A lost PASS or a SMOKE FAIL stays RED.

Change:

| # | Change | Why it does not weaken a correctness gate | Saves per full batch |
|---|---|---|---|
| G1 | **Headless engine suite in its own lane** (its test binary is already built at merge; run it beside crates, captures and test262) | Same tests, same tree; only the schedule moves. Needs one trial batch gated both ways (the lanes doc's own method) to check CPU contention against the load gate | ~14-16 min (lanes block from ~2,150 s to ~1,200 s) |
| G2 | **RS-PAIR only when** A/B flags a mover or a candidate-only cut, or a member is on `REQUEST_PATHS` or flips a default (CLAUDE.md rule 3); otherwise in the 02:00 nightly, develop vs the previous nightly's develop, with the banked per-batch binaries to bisect | A/B loads the same 19 sites in both arms and flags any frame change beyond noise; a loads or looks_right flip is a frame change. Not covered per batch: a readable-only loss with an unchanged frame, which the nightly catches within a day. **This is the one item that delays a check rather than duplicating it: the lead's call** | ~18 min, plus the recheck on about 1 batch in 4 |
| G3 | **Real window: SMOKE + startup per batch; the full 605 set only when a member touches the app's event loop or chrome** (`crates/hiwave-app/`, `rustkit-viewhost`, the presenter); full x2 stays nightly | The full set caught nothing in the window beyond what SMOKE did; it already runs every night | ~6.5 min on engine-only batches |
| G4 | **app x1 per batch, x3 in the nightly** (flake hunt) | Every app test still runs on every batch; only the repeat moves | ~1.3 min of crates lane (off the critical path after G1) |
| G5 | **Add rustkit-image and rustkit-viewhost lib tests to the gate's SUITES** | Adds coverage the batch-PR CI has and the gate lacks; a prerequisite for C1 | costs < 1 min |

### Batch-PR and develop CI

| # | Change | Why | Saves |
|---|---|---|---|
| C1 | **Retire unit-suites, render-suites, capture-suites and pr-swarm/pr-aggregate on batch PRs** (after G5) | Every suite is in the gate on the same tree; pr-swarm is the campaign the gate runs too. These four run on aftermath's runners, so they also overlap timed runs (the set-asides #2002 now detects) | ~25 runner-min on aftermath per batch; ~19 min wall of the batch PR |
| C2 | Keep js-suites and vendored-suites on ubuntu | Linux coverage of js/bindings and the only run of the vendored upstream tests; not on aftermath | |
| C3 | **Develop Compile: compile only** (`--no-run`), or skip the tests when the pushed tree equals the banked gated tree | The landed tree is the gated tree. This job starts when develop moves, the same moment the c2x job starts (12-17: a c2x pass set aside for a CI job beside it) | ~6 min of aftermath runner per landing |
| C4 | Fold parity-metrics (weekly) into nightly-swarm's artifacts | Same 26 cases, captured twice | one campaign a week |

### Retire (always green for a long time AND covered elsewhere)

1. Batch-PR CI unit-suites, render-suites, capture-suites (covered by the gate's crate suites, after G5).
2. Batch-PR CI pr-swarm + pr-aggregate (covered by the gate's campaign stage; also nightly-swarm).
3. Develop Compile's post-landing test runs (covered by the gate on the identical tree).
4. app2 / app3 in the per-batch gate (moved to the nightly, not dropped).
5. Per-batch RS-PAIR as an unconditional stage (moved to movers-only + nightly; see G2).
6. Per-batch full real window (moved to nightly; SMOKE stays; see G3).
7. parity-metrics' own capture (C4).

Not retired, though quiet: campaign (35 s), board (147 s) and anim (122 s). They are cheap, they guard pixels nothing
else pins, and anim is too new to judge. Revisit at the three-week suite review.

## 4. Gate time saved, and the benchmark runs it buys

| | Per full batch |
|---|---|
| G1 headless lane | ~15 min |
| G2 RS-PAIR movers-only | ~18 min (+ rechecks) |
| G3 SMOKE instead of full 605 (engine-only batches) | ~6.5 min |
| **Serial-queue time freed** | **~35-40 min of ~78 min** (gate ~60 + RS-PAIR ~18) |
| C1 + C3 aftermath runner time freed | ~30 runner-min per batch + landing |

At about 5 batches a day that is about 3 h a day of aftermath's serial queue, and fewer timed runs set aside for
CI overlap. Spend it on benchmarks, all through `gate_busy.sh` (quiet machine, CI records checked), counters gating
and wall-clock report-only (the perf-measurement track):

| Cadence | Today | Proposed |
|---|---|---|
| Every develop landing | census2x quick (c2x job) | census2x quick **plus `--counters`** (fixed inputs: a counter rise beyond the base-vs-base range goes to the lead as a finding), Speedometer headless x3 vs the previous landing, MotionMark headless 1 pair. Wall-clock report-only against the committed controls. About 35-40 min per landing, which is what G1-G3 free |
| 10:00 / 18:00 | MotionMark 3 pairs + JetStream (skips, 30 min cap) | unchanged |
| 02:00 nightly | + Speedometer x5, MotionMark headed, full real window x2, controls | + **app x3 flake hunt**, **RS-PAIR develop vs previous nightly**, **Ladybird MotionMark + census2x quick** (a cross-engine control for machine drift; Ladybird's build does not change, so a Ladybird move is the machine) |
| Weekly | Ladybird (Sunday) | census2x `--full` (every scale, 10 iterations), JetStream without skips (5,400 s cap), Ladybird rebuild check |

Net: benchmark runs per day go from about 3 MotionMark/JetStream slots + ~6 census2x passes to about 8 landing
benches (census2x + counters + Speedometer + MotionMark) + the 3 slots, and Ladybird from weekly to nightly.

## 5. Not verified

- The headless-lane saving (G1) is an estimate from stage times; lanes slow each other, so it needs one batch gated
  both ways.
- RS-PAIR runtime is from `times.txt` start/end lines; app-budget arm reruns are inside it.
- HiWave MotionMark and Speedometer run walls per landing are from earlier PR reports (Speedometer 5 pairs took
  45 min on batch 168; census2x quick ~4 min a pass); JetStream on HiWave hits its 30 min cap, so it stays out of
  the per-landing set.
- "Caught" counts start 2026-11-20; a suite quiet for four weeks may have caught things earlier.
- GitHub job times are from one batch (242) and one develop push.
