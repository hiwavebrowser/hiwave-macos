# Stress category: Speedometer, MotionMark, JetStream

A separate measurement category (owner, 2026-11-11). Three public benchmark
suites, pinned, served from this machine only, scored per binary. Its
numbers live in their own report (`report.py`); they are not part of the
chrome board, RS1, WPT or the parity campaign.

| suite | pin | runner hook |
|---|---|---|
| Speedometer 3.1 | `WebKit/Speedometer` `release/3.1` @ `1386415b` | `index.html?startAutomatically=true`, `globalThis.benchmarkClient` |
| MotionMark 1.3.2 | `WebKit/MotionMark` tag `release/MotionMark1.3.2` @ `0e740d50` | `MotionMark/index.html` + `benchmarkController.startBenchmark()` (what the Run Benchmark button calls); `developer.html?suite-name=…&test-name=…` for one subtest |
| JetStream 2.2 | `WebKit/JetStream` branch `JetStream2.2` @ `332d8ee1` | `index.html?report=true`: starts itself, POSTs its results JSON to `/report` |

Full shas, licences and build notes are in `pins.json`.

## Files

- `pins.json`: repository, ref, sha and licence note per suite.
- `fetch.sh`: checks the suites out at those shas into `$STRESS_SUITES`
  (no default: every tool here stops without it). The only network use here. The
  suites are never committed to this repository. None needs a build step:
  Speedometer commits every workload's `dist/`.
- `run.py`: one run of one suite on one binary; writes one JSON record.
- `reporter.js`: the in-page half. `run.py`'s server adds it to the runner
  page it serves (the checkout on disk is not edited, and `run.py` refuses a
  checkout that is dirty or off its pin). It wraps the suite's own client
  callbacks and POSTs progress, errors and the result to the serving origin.
- `report.py`: median, min-max and N per suite, and base vs candidate;
  `--paired` and `--make-control` for paired sessions.
- `paired.py`: one paired session (base and candidate interleaved by round).
- `controls/`: base-vs-base controls, one per suite, engine and machine.
- `census2x.py`: the fourth suite, our own pages (below).

## Commands

```bash
tools/stress/fetch.sh                                   # once per machine

# HiWave, real window (takes ~/.claude/realwindow.lock, needs HID idle >= 180 s;
# the app it starts is the only process it stops)
python3 tools/stress/run.py --suite speedometer --engine hiwave --binary target/release/hiwave --label develop
python3 tools/stress/run.py --suite motionmark  --engine hiwave --binary target/release/hiwave --label develop
python3 tools/stress/run.py --suite jetstream   --engine hiwave --binary target/release/hiwave --label develop

# HiWave, no window (parity-capture's live loop)
python3 tools/stress/run.py --suite speedometer --engine hiwave-headless --binary target/release/parity-capture --label develop

# Chrome reference (headless; --headed takes the real-window lock)
CFT="<repo>/.browsers/chrome/mac_arm-148.0.7778.216/chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing"
python3 tools/stress/run.py --suite speedometer --engine chrome --binary "$CFT" --label cft148

# Ladybird reference (a release build from source; headless, loopback-only sandbox over its whole
# process tree). The binary is --binary or STRESS_LADYBIRD; the record's `ladybird_build` (commit,
# preset, CMake options, compiler) comes from build-receipt.json above the binary, or STRESS_LADYBIRD_RECEIPT
STRESS_LADYBIRD="<Ladybird.app>/Contents/MacOS/ladybird" python3 tools/stress/run.py --suite motionmark --engine ladybird

# Report
python3 tools/stress/report.py                          # median, min-max, N
python3 tools/stress/report.py --subs                   # with per-subtest medians
python3 tools/stress/report.py --compare develop cand   # exit 1 on a regression
```

Paired sessions (perf-measurement track, Step 4): base and candidate interleaved
by round, judged on the per-round paired difference against a base-vs-base
control from the same machine:

```bash
# one session: 5 rounds, base first in odd rounds, candidate first in even ones
python3 tools/stress/paired.py --suite speedometer --engine hiwave-headless \
    --base base/parity-capture --cand cand/parity-capture --pairs 5 --session b167 --out runs -- --env HIWAVE_NESTED_CONTEXTS=1
# the verdict: score regression below -max(1%, the control's score range);
# a workload is a mover only outside the control's per-round range
python3 tools/stress/report.py --paired base-b167 cand-b167 \
    --control tools/stress/controls/speedometer-hiwave-headless-aftermath.json runs
# a control: one binary under two labels, interleaved (10 rounds), on the machine that will use it
python3 tools/stress/report.py --make-control ctlA ctlB --host-name aftermath \
    --control-out tools/stress/controls/<suite>-<engine>-<host>.json <runs>
```

`controls/` holds the committed controls. A control applies only on the machine
it was made on: run.py records `host.hw_id`, an HMAC-sha256 of the platform id
keyed with a random salt made once per machine and kept only on it
(`~/.config/hiwave/hwid-salt`, mode 600; never copy or commit it; a salt file
with another mode or not 64 hex digits is not used, and the run records no
`hw_id` and says why in `hw_id_problem`), so the same
machine keeps its id and the id cannot be linked to the platform id elsewhere.
The report refuses another machine's control; an OS update
since the control is a warning. Records older than `hw_id` match on the model
(cores, architecture) with a warning. paired.py labels each session
`base-<session>` / `cand-<session>`, and the report refuses a label whose round
was recorded twice or an arm run with two binaries (two sessions mixed). The
Speedometer control on Aftermath (2026-12-02, develop a6500714, 10 pairs): score
per round -0.45..+0.47%; most workloads within +-1.5%, Angular -3.2..+6.2% and
ES6-Webpack -7.8..+3.9%. MotionMark and JetStream controls accumulate from the
nightly's head-vs-head control run (`~/periodic/control.jsonl` on Aftermath).

Finding where a suite stops:

```bash
# every subtest start is reported; the record's last_progress is where it stopped
python3 tools/stress/run.py --suite speedometer --engine hiwave --binary … --trace
# one workload / one subtest (a partial run: kept apart from full runs in the report)
python3 tools/stress/run.py --suite speedometer --only TodoMVC-JavaScript-ES5 --iterations 1 …
python3 tools/stress/run.py --suite motionmark  --only Multiply --test-interval 10 …
python3 tools/stress/run.py --suite jetstream   --only FlightPlanner …
# headless, with the engine's event log (requests by origin, script errors,
# unsupported APIs): the engine is left to end its own live window
python3 tools/stress/run.py --suite speedometer --engine hiwave-headless --binary target/release/parity-capture \
    --timeout 60 --until-exit --keep
```

Per-frame stage split (FRAME-STAGES; docs/diagnostics/2026-11-17/motionmark_stage_split.md):

```bash
# one MotionMark subtest held at a fixed complexity (the suite's own fixed controller)
python3 tools/stress/run.py --suite motionmark --only "Canvas Arcs" --complexity 100 --test-interval 10 \
    --engine hiwave-headless --binary target/parity/parity-capture --frame-stages
python3 tools/stress/run.py --suite motionmark --only "Canvas Arcs" --complexity 100 --test-interval 10 \
    --engine chrome --binary "$CFT" --frame-stages
```

`--frame-stages`: the headless engine prints one `Frame stages ...` line per
live turn (parity-capture `--frame-stages`: script, canvas raster, build,
layout, display list, render and its acquire/execute/present, the wait before
the turn); Chrome writes its own startup trace (JSON). The record's
`stage_split` has the per-frame medians (`frame_stages.py`, which also reads
a kept log or trace by hand); the log and the trace are kept in `<run>.work/`.
Not for `--engine hiwave`: the app prints no per-turn line yet, and a headless
run has no present to time.

## Load

The Mac's rule (2026-11-11): a run starts only below a 1-minute load of 6,
and its score counts only if it started below 3. `run.py` waits for the load
to come under `--max-load` (default 3; up to 6 for a run that only looks for
where a suite stops) for `--load-wait` seconds, then gives up with exit code
2. Every record carries `load_avg_before`; `report.py` leaves out any run
that started at 3 or more and counts it in its `disc` column. One suite run
at a time, and none beside a cargo job. Do not `nice` a suite run: a niced
run measures the scheduler, not the browser (builds are niced; benchmarks
are not).

None beside a CI job either, and that is read from the CI runners' own job
records, not sampled (CI-OVERLAP-DETECT: a 7 s compile between two 5 s
samples went unseen twice on 2026-12-17). Each runner writes one
`_diag/Worker_<YYYYMMDD-HHMMSS>-utc.log` per job, named for its start and
last written at its end; `ci_windows.py` lists the jobs whose span meets a
window (`--from`/`--to`, epoch seconds; exit 1 when there is one, 2 when the
records cannot all be read). `HIWAVE_CI_DIAG` names the runners' `_diag`
folders (':'-separated, globs allowed). It fails closed: a named folder that
is missing or has no listener log (`Runner_*-utc.log`: a live runner always
keeps one there, so an empty folder or a runner's root fails too), a glob that
finds none, a folder that cannot be listed and searched, a record that cannot
be inspected or has no real date in its name, or any other error is exit 2,
never "no CI". A runner's newest record without its closing `Job completed.`
line, written in the last two minutes, is a job still running and counts
until now (a running job's log is written only about every 10 s). A job on a
runner with the pre-job hook works in two spans: from its arrival to the
hook's start (the runner downloads and unpacks the job's actions before the
hook runs), which always counts, and from the hook's release to its end. While
the hook holds the job (a live process whose command is the hook) nothing else
counts; a hook that cannot be shown to hold it (its process gone or not the
hook, no finish line) leaves the job counted from arrival to end. Every record
carries `ci_overlap` (the jobs, each with its `spans`; `[]` none; `null` when
the check was not made), and `report.py` leaves a run with any out, or with
`null`, and counts both in `disc` (the `null` ones also in `ci?`, labelled "ci
not checked"); `run.py` never stops on a failed check, it keeps the record.

On Aftermath, `scripts/gate/gate_busy.sh` (deployed as `~/gate_busy.sh`) runs
the same check over each timed run's window when its watch stops, so the
gate's timed stages, the c2x passes and the periodic runs set such a run aside
too, and set it aside when the check cannot be made. Its host values (the
runner folders, the runners' account) come from a host-local file, not the
repo (see the script's header).

**Fail closed can starve the measurements.** A runner removed or re-registered
while `HIWAVE_CI_DIAG` still names it, a glob that stops matching, one stray
bad `Worker_` record, or records the measuring account cannot search make
every run "not checked": the gate sets each aside and `report.py` scores none
until the setting is fixed. Each such run is logged, and the gate job prints
`CI NOT CHECKED: N timed runs since HH:MM ...` in its summary
(`gate_ci_unchecked_summary`), so a day of them is seen that day.

## The run record

One JSON file per run in `--out` (default `stress-runs` beside `$STRESS_SUITES`):
`suite`, `suite_sha`, `engine`, `binary`, `binary_sha1`, `label`, `status`,
`score`, `sub_scores`, `wall_s`, `load_avg_before`/`after`, `errors` (what
the page threw or logged with `console.error`), `last_progress`,
`log_findings` (lines of the app's log that say a script was stopped or the
process died), `engine_errors`, `engine_errors_refused`, `frames`,
`off_machine`, `offline_checks`, `ci_overlap`,
`engine_flags` and, when the run did not finish, `log_tail`.

`errors` is what the page heard: the window's `error` and
`unhandledrejection` events and `console.error`. `engine_errors` is what the
engine logged as uncaught (the app's console log, first 20), whether or not
the page heard it: as of 2026-11-15 the engine fires no `error` event at the
window for an uncaught exception
(docs/diagnostics/2026-11-15/error_event_cft148.json is Chrome's answer), so
a run can have `errors: []` and a full `engine_errors`. Read both.
`engine_errors_refused` counts the log lines that read like such a record
but do not start with the engine's own line prefix (they are not listed).
It should be 0; when it is not, the summary line says so: read the log.

`frames` (MotionMark) is, for each test that finished, its frames in up to
twelve steps of rising complexity (`from`, `to`, `frames`, `mean_ms`,
`max_ms`, `fps`), how many frame lengths were not a positive number
(`unusable`), and the complexity each ramp settled on (`ramps`). A test
scores about 0 when no step holds the target frame rate.

`engine_flags` is every `HIWAVE_` variable the engine process was started
with: the suite's own (below), what `--env` asked for, what the offline
checks force, and whatever the shell had. `{}` for Chrome. A score is read
with its flags: two runs whose `engine_flags` differ did not measure the
same engine. Records from before 2026-11-15 have no such key.
`HIWAVE_STRESS_TURN_BUDGET_MS` is listed there only for a real-window run
that raised the budget (the app is started with it, at the run's number);
`live_turn_budget_ms` has the number for either HiWave engine.

### What a suite's engine is started with

`SUITE[...]["env"]` in `run.py` holds the engine variables a suite cannot
run without; `run.py` passes them to both HiWave engines for that suite,
under `--env` (so `--env NAME=0` still switches one off for a run that looks
at the suite without it) and under the offline checks' own settings.

| suite | variable | why |
|---|---|---|
| motionmark | `HIWAVE_NESTED_CONTEXTS=1` | MotionMark's runner loads each test in an iframe and waits for its `load` event. The engine issues no request for a frame unless nested browsing contexts are on (off by default), so without the flag the suite never starts. |
| speedometer | `HIWAVE_NESTED_CONTEXTS=1` | The same: Speedometer 3.1 runs every workload in an iframe. Without the flag a headless run reports `client-ready` and then idles until its timeout (a Linux lane machine, 2026-11-30; the batch gate passed the flag itself, so the Mac never hit it). |

JetStream and the control page get none. Speedometer scores are comparable across the change: the batch gate's runs always passed the flag, and a direct `run.py` Speedometer run without it never produced a score (it idled to its timeout), so no earlier record needs rebasing.

`status`: `ok` (a score was read), `invalid` (the run was not offline), `failed` (the suite itself reported a
failure), `hung` (nothing from the page for `--stall` seconds), `timeout`,
`exited` (the engine process ended first), `interrupted`.

Scores are upstream's own, higher is better: Speedometer's `Score` (its
`sub_scores` are per-workload milliseconds, lower is better), MotionMark's
score with its bootstrap bounds in `detail`, JetStream's geometric mean of
the per-benchmark scores in its `/report` body.

## Offline

Offline is a condition of a run, not a note on it. Anything seen leaving
this machine ends the run as `invalid`: exit code 1, `score` null (what it
read is kept as `discarded_score`), and `off_machine` says what was seen and
how. How each engine is observed:

- **chrome**: every non-loopback request goes to a local sink proxy that
  refuses and records it. What Chrome asks for itself whatever page is open
  (sign-in, component update, autofill hosts) is listed apart in
  `browser_own_requests`: the sink refused those too, so they did not leave
  the machine. Anything else the sink saw is the page's and invalidates.
- **hiwave** (real window) and **hiwave-headless**: the engine is started
  under a seatbelt profile (`sandbox-exec`, `SANDBOX_PROFILE` in `run.py`)
  that refuses every outbound connection that is not to this machine, the
  resolver included. So the run cannot leave the machine, however short the
  attempt. That it *tried* is read from the engine's own request log
  (`HIWAVE_CONSOLE_LOG=1`: one `net start GET <url>` line per request,
  script `fetch()`/XHR included) and from every other URL in its log. The
  process's sockets are also sampled once a second (`lsof -i`); a sample
  lsof did not answer is counted as failed, never as clean, and a run with
  no answered sample is `invalid` (`unobserved`). Headless runs left to
  finish (`--until-exit`) check the event log's request origins too.
  Limits: the sandbox holds the engine's process and what it forks, not
  another service's process. The app's WebKit views
  (`HIWAVE_RUSTKIT_CHROME=0`) fetch through `com.apple.WebKit.Networking`,
  so `run.py` forces the RustKit chrome on and applies the request-log
  settings last, after `--env` and whatever the shell had (it also drops
  `HIWAVE_CONTENT_THREAD`, which the chrome depends on). A run whose own
  log has no `net start` line for the runner page, or whose app did not
  start with `Chrome: RustKit`, is `invalid` (`unobserved`). The request
  log costs a log line per request, on both arms alike.
- **every sandboxed engine** (hiwave, hiwave-headless, ladybird): after the
  run, the kernel's sandbox deny log (`log show`, sender `Sandbox`,
  `network-outbound`) is read for the run's window. Any refused outbound
  connect from a process of the run's tree (the main process and every
  helper seen while it lived) makes the run `invalid`, listed under
  `off_machine.sandbox_denials`. The log is trusted only when this run's
  canary (a connect to TEST-NET-3 under the same profile, outside the run's
  tree) is itself seen refused there; then `offline_checks` lists
  `sandbox deny log (canary seen)`. When the canary is not seen (the log
  cannot be read, or the machine does not report sandbox denials, as on
  some laptops) the check says nothing either way and is not listed.
  Measured 2026-12-17 on aftermath: the kernel logs no deny for this
  profile's refused connects (the canary's connect fails with EPERM and no
  `network-outbound` line appears; SBPL refuses `(with report)` on a deny),
  so there the check is never listed and costs its canary wait
  (`DENY_CANARY_WAIT_S`). The Ladybird control is caught by its own log
  instead: `--suite control --engine ladybird` ends `invalid` with
  `engine_log_urls: 203.0.113.1`.
- **positive control**: `--suite control` serves a page that tries one
  off-machine fetch (TEST-NET-3) and then reports a score. It must end
  `invalid` on every engine; run it when the harness or the app's logging
  changes. (2026-11-11, develop 48b1191f: `invalid` on chrome, headless
  and the real window.)
- **the app's own start-up**: on a profile with no fresh filter-list cache
  HiWave downloads EasyList and EasyPrivacy when it starts. `run.py` gives
  its throwaway profile this machine's cached copies
  (`easylist.txt` and `easyprivacy.txt` from
  `~/Library/Application Support/hiwave/filter-lists` or
  `$STRESS_FILTER_LISTS`: those two names only, real files only, links not
  followed; public lists, nothing personal) so no request is
  made, and refuses to start (exit 2) when there is no cache to copy. Both
  launches of the app (the one that writes its first-run state and the one
  on the runner page) are watched.

The suites themselves reference no off-machine subresource at these pins
(0 `script`/`img`/`link`/`iframe` tags with an absolute URL).

## Headless or window

`hiwave-headless` runs the same engine and the app's 15 s script budget
(`parity-capture --live-ms`: timers on the real clock, `requestAnimationFrame`
as a 16 ms frame timer), but presents nothing: frames are drawn offscreen and
never reach a window. Between turns it waits as the app's content thread
does (PACE1, `rustkit_engine::content_turn_wait`); its turns are its own, not
the content thread's, so its pacing is close to the app's, not the same. It
is a fair arm for script-bound scores (Speedometer, JetStream) and for
finding what blocks a suite. MotionMark measures frames reaching the screen,
so its score of record is the real window's. Do not mix engines in one
comparison: `report.py` keeps them apart.

**A headless frame rate is an upper bound, not the app's.** On the same page
(`docs/diagnostics/2026-11-15/long_turn_resume.html`, Windows) the capture ran
59 frames/s where the app's content-thread loop ran 35-37; until the capture
drives the app's loop itself (row CAP1), read a headless MotionMark score as
what the engine allows, not what the app shows. Runs record which wait the
binary used (`live_pacing`): runs from before PACE1 (`window-thread`) waited
at least as long as the last turn took and are not comparable with later
ones. Since PACE1 a fetch that arrives while the loop waits with no timer set
is handled up to 50 ms later than before (the content thread's wait does not
wake on it), so headless load-to-script latencies (`scripts/diagnose.py`,
`tools/parity_oracle/img_load_log.mjs`) can move by up to one 50 ms tick
against earlier runs.

**No timer horizon (TOPLEVEL-CLOCK-REAL).** Before #1637 the engine ran a
page's timers ahead after `load` on a virtual clock up to `--timer-horizon-ms`
(5 s by default, the app's too): at top level, 2.5 s of a page's timed work
after `load` ran in 1-2 ms of real time, and `performance.now()` jumped with it
(`docs/diagnostics/2026-12-03/toplevel_clock_real/findings.txt`). An iframe
had no such pass. Since #1637 a live page (the app's content views,
`parity-capture --live-ms`) has no horizon; a capture without `--live-ms`
keeps the 5 s as its settle. `run.py` starts the headless engine with
`--timer-horizon-ms 0`, so every timer and frame waits for real time, and
records it (`timer_horizon_ms`). `report.py` labels a headless record without
the field `<label> (pre-fix clock)` and never compares it with a later one.
A paired session (`--paired`, `--make-control`) keeps its labels as recorded,
so a session taken before the fix still pairs within itself; arms from both
sides of the fix are NOT ONE SESSION. A control says which clock its runs had
(`clock`; the committed controls predate the field and count as `pre-fix`),
and a session held to a control from the other clock gets a warning to remake
it.
The app's webview runs on the engine's live horizon (`LIVE_TIMER_HORIZON_MS`,
0 since #1637), so the app and a headless run keep the same clock after
`load`. App records carry `timer_horizon_ms` too (`run.APP_TIMER_HORIZON_MS`),
and an app record without it is labelled pre-fix the same way: that is every
app run before #1637, and also any app run taken between #1637 and the change
that added the field (CLOCK-FOLLOWUP).

Figures taken before #1637 (scores, timings and latencies after `load` in
this file's history, the committed controls, and the diagnostics they cite)
are pre-fix-clock figures: a page's timers and frames after `load` ran ahead
of real time, so anything a page timed across them read short. They stand
as receipts of their date; compare new runs only with runs taken since.

## Raising the live-turn watchdog (blocker hunts only)

Since 2026-11-21 (owner) a running live script is stopped at 30 s (`rustkit_engine::LIVE_SCRIPT_STOP_MS`,
`EngineConfig::live_script_stop_ms`; the app and parity-capture with `--interrupt-scripts`), apart from
the turn's 5000 ms allowance of script time (`EngineConfig::live_turn_budget_ms`), which only decides
whether another callback starts in the turn (frame pacing). Until then the allowance was also the stop:
MotionMark 1.3.2's end-of-test analysis (2500 bootstrap iterations, 3-8 s) died at it, and the stop ended
the animation loop and every later test. Chrome has no stop at all. To raise both for a blocker hunt:

    HIWAVE_STRESS_TURN_BUDGET_MS=60000 python3 tools/stress/run.py --suite motionmark --engine hiwave-headless --binary <parity-capture>

- For the HiWave engines; refused for Chrome. `hiwave-headless` gets it as `--live-turn-budget-ms`
  (with `--interrupt-scripts`, which the flag requires). The app (`--engine hiwave`) reads the variable
  itself when it builds a content view's engine, and run.py starts it with the run's number; a run
  without a raised budget starts the app with the variable removed, whatever the shell had. The app
  honours it only beside `HIWAVE_CONSOLE_LOG` (which this harness always sets and a normal launch does
  not have) and only up to 300000 ms; run.py refuses more for the app, and refuses the variable in
  `--env` (it would not be recorded). An app started any other way is unchanged: 5000 ms allowance,
  30 s stop.
- Off unless set; the engine's default does not change. Whole milliseconds, 1 to 3600000; above the run's
  wall limit it is clamped to that limit.
- It raises the allowance, and the stop with it (the stop is never below the allowance), so a raised run
  paces frames differently even when no single callback runs long. Fine for finding blockers; not a
  measurement of the default engine.
- Said loudly at the start and in the closing line (run.py and parity-capture both print it), and recorded
  as `live_turn_budget_ms` in the run record (`null` for a normal run). `report.py` leaves such runs out,
  and never mixes them with default runs; `report.py --raised-budget` reports them on their own.

What one long turn does, on the same page (`docs/diagnostics/2026-11-14/long_turn_engine.html`: a
requestAnimationFrame callback that runs 6 s after 4 s, a timer that runs 6 s at 12 s), in Chrome for
Testing 148 (`long_turn_cft148.json`, by `long_turn_chrome.mjs`) and in the engine at the default and at a
raised budget (`long_turn_engine.json`, by `long_turn_engine.py`).

## Landing rule (proposed)

`report.py --compare BASE CAND`: the candidate regresses when its median is
below the base's median by more than `max(3 %, the base's min-max spread)`,
both at the same N on the same machine in the same session. Exit code 0
only when every suite either label has runs for was compared and came out
within noise or improved. Every other outcome is a finding and exits 1: a
regression, a base with no score (none ran, none finished, or all were
discarded for load), a candidate with no score, a candidate that failed
any of its runs, a different N on the two arms. Nothing compared at all (a
mistyped label) exits 2. A finding is read before it is rerun.

Real-window runs check that the seat is idle (HID idle >= 180 s) when they
take the lock, waiting for it if need be, and once more immediately before
the app starts, after the load wait. There is no time-of-day rule: the
owner removed the evening no-window rule on 2026-11-16.

## Census2x: our own pages, 2x the heaviest site

The design is `docs/design/CENSUS2X_BENCH.md`. The pages are generated, not pinned:
`tests/stress/census2x/generate.js` (node) writes them from `targets.json` and its seed under
`$STRESS_SUITES/census2x/<page-set sha>/`, and the page-set sha stands in for the pin. The pages
time themselves (`bench.js`, performance.now(), phase by phase) and post each run's record to this
server as progress (`c2x-run`); `census2x.py` turns the records into the result.
The result carries the page set's sha (`page_set`) and the git tree of `tests/stress/census2x` it
came from (`page_set_tree`, `+dirty` for uncommitted changes), and the verdict line prints both
(`pages <sha> (tree <tree>)`). When they differ between two results the pages changed, so a score
move between them is not an engine move.

```bash
python3 tools/stress/run.py --suite census2x --engine chrome --binary "<CfT 148>" --quick
python3 tools/stress/run.py --suite census2x --engine hiwave-headless --binary target/parity/parity-capture \
    --quick --chrome-ref <chrome census2x result>.json
python3 tools/stress/run.py --suite census2x --engine hiwave-headless --binary <parity-capture> --counters
python3 tools/stress/run.py --suite census2x --engine hiwave-headless --ab <base> <head> --chrome-ref <chrome>.json
python3 tools/stress/run.py --suite census2x --engine ladybird --quick --chrome-ref <chrome>.json
```

- Ladybird (`--engine ladybird`) takes `--chrome-ref` like the HiWave engines, but not `--counters`
  or `--ab`. On Aftermath the c2x job records whether the Ladybird build is there (`ladybird.txt`,
  with its commit); it does not run it on every pass. A weekly job does (Sundays from 03:00, queued by
  the c2x trigger behind any gate, same idle and CI rules as a pass): one census2x quick run against the
  newest Chrome reference and one MotionMark run.

- `--quick` (the default): 1x and 2x, 3 iterations. `--full`: every scale, 10 iterations.
  `--counters` (HiWave): 1x once, each page top-level with `HIWAVE_BENCH_HOOKS=1` and `RUSTKIT_WORK_COUNTERS=1` (the engine's `window.__hiwaveBench.snapshot()` reads the work counters); a counter pass,
  never scored. `--only svg-inline` (or a page file stem) runs part of the set.
- The result opens with a flat `summary` block whose keys are a contract (`census2x.py` lists them;
  the Aftermath c2x job reads them): `score`, `totals`, `cold`, `status`, `broken`, `flags`, the
  build, page set, mode and machine. The detail follows under `census2x`.
- `score` = 100 x geomean over the 2x pages of (Chrome warm ms / this engine's), pages broken on
  either side left out and listed. It needs `--chrome-ref`, which is refused (exit 2) when that
  result ran another page set.
- An engine launch runs at most five runs of one page file: HiWave allows a page 500
  script-initiated requests in its life (rustkit-net `FetchLimits`), shared with its frames, and a
  run posts about 50 times. Warm times leave out a launch's first run. A page that posts nothing
  for 60 s is a HANG in its last phase, an engine that exits a CRASH; the next launch goes on from
  the next run, and a page file that loses two launches is left (NOT RUN, `census2x_abandoned`).
  A script-mode page that breaks is retried at half the size, one launch each, until one passes
  (`last_passed_n`, `first_broke_n`).
- Clock check: the page posts right before and right after each timed span, each post carrying the
  page clock as it went and as the post before it returned, and the server stamps every arrival on
  its own clock. A post arrives between its going and its return, so if the page clock keeps time,
  the server's gap between a span's two posts lies inside the range the page clock gives (start
  post back to end post going, at least; start post going to end post back, at most). A slow post
  widens the range; a page clock running fast or slow falls outside it. Per phase (scroll steps
  summed), a gap outside the range by more than max(5%, 2 ms) is CLOCK SUSPECT, and the run's
  score is void (`score_void`, `clock_suspect`). `Date.now()` rides along for diagnosis only.
- Exit code: 0 the set ran (broken pages are in the summary), 1 the run failed (hung, crashed or
  timed out past the relaunches), 2 it could not start.

