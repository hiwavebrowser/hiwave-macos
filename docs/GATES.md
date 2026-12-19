# Gates — every parity threshold in one place

The owner, 2026-11-06: "keep these figures handy so we can tweak them later." Each gate's
number lives in exactly one constant; this file says where, what it compares, and why
it is the value it is. Change the constant and this table together.

| Gate | Compares | Threshold | Constant | Set / changed |
|---|---|---|---|---|
| Chrome board (our own UI pages, 42 rows) | pixels and geometry vs the pinned Chrome for Testing 148.0.7778.216 (`PARITY_CHROME_PATH`, required) on `chrome_fixtures/board.json` | **green at ≤ 0.5 % pixels, OR 0 geometry diffs (and 0 join failures) and ≤ 1.5 % pixels**; a row whose geometry compare did not run has only the first rule; `BOARD.md`'s `gate` column says which rule made a row green | `scripts/chrome_board.py` `PIXEL_GATE_PCT` (0.5), `GEOMETRY_PIXEL_GATE_PCT` (1.5), decided only in `row_is_green()` / `green_rule()`; `--rescore <board.json>` re-scores an old run | 0.5 % CH0 definition of done (11-04); second rule added 11-06 (owner): a row whose geometry matches Chrome to 0.5 px and differs only by rasterisation (CoreText vs Skia anti-aliasing) is done |
| Chrome board geometry | (box, axis) pairs vs Chrome rects on the join selector | 0.5 px per pair; the count is reported, the second pixel rule needs 0 | `scripts/layout_oracle_gate.py` `compare_case` | CH3.A1 |
| 26-case campaign | pixels vs banked Chromium captures, per reduced case | regression only: a case fails if its diff grows by more than the allowed step vs the banked baseline; the mean (~1.1 %) is reported, not gated | `scripts/parity_gate.py` `--fail-on-regression` (Linux gate runner uses +1.0 point) | since the parity trench |
| Real-site board LOOKS RIGHT | first-viewport pixels vs Chrome, per live site | **≤ 20 %** (was 15 %); Chrome-vs-Chrome noise above the bound scores "unstable", not fail | `scripts/realsite_board.py` `LOOKS_RIGHT_MAX` (scorer_v2.py's unused copy removed) | 15 % at T1; 20 % 11-06 (the owner: "for now") |
| Real-site board LOADS | RustKit's capture finished and its frame is not blank: non-background pixels (any channel > 8 from the dominant colour) | blank only when **< 2 % AND < half of Chrome's own fraction** for the site (the oracle screenshot); the plain 2 % floor when there is no Chrome frame, or when Chrome's own frame is under 2 % too ("oracle-blank": a blank frame is never judged against a blank oracle, and does not pass). A failed LOADS also zeroes READABLE | `scripts/realsite_board.py` `BLANK_MIN_FRACTION`, `BLANK_CHROME_RATIO`, `frame_is_blank`; `scripts/scorer_v2.py` BLANK_SHELL uses the same rule | 2 % at T1; relative to Chrome 2026-12-07 (chatgpt: ours 1.99 %, Chrome 3.29 %, whole page drawn) |
| Real-site board READABLE | first-viewport words Chrome shows that RustKit's text runs contain | ≥ 80 % | `scripts/realsite_board.py` `READABLE_MIN` | T1 |
| RS-PAIR (real-site board, both arms) | the real-site board run with develop's binary and the candidate's, on live sites; with `--app-budget-arm`, a site whose capture ran a script over the 5 s budget is captured again at the app's budget (`LIVE_SCRIPT_BUDGET_MS`, read from `webview_rustkit.rs`) and with the app's stop (`--interrupt-scripts`: a script still running at the budget is stopped), scored beside the primary | RED: a check (loads, readable, looks right) flips pass to fail, except: Chrome's words moved > 15 % (unstable), RustKit's within 5 % while Chrome's moved > 5 % (Chrome-side), a live-variant site (settle on replay), Chrome's reference unstable, a capture whose settle was cut short in the base arm or both (NOT COMPARABLE, listed with the reason; BOARD-CUTSHORT); cut in the candidate arm only, the base settled, it is lost as `site:cut` (a possible slowdown), but given both binaries (`--base-bin`, `--cand-bin`) the site is first captured again, 3 runs per arm alternating base and candidate, and `site:cut` is lost only if the candidate's cut rate is higher than the base's (else live variance, a `RS-PAIR RECHECK` line with the tally). A capture ended by parity-capture's memory cap (`cut: memory`, `--max-rss-mb`, default 6144) is NOT COMPARABLE in either arm, the candidate's alone included, never lost. A loss in the app-budget arm is lost (`site:app-budget:check`, what a user sees); a 5 s loss the candidate's arm passes is a speed note. The primary bar stays at 5 s | `scripts/gate/rs_pair.py` `CHROME_WORDS_UNSTABLE`, `RUSTKIT_WORDS_STEADY`, `CHROME_WORDS_MOVED`, `FLAKES`, `RECHECK_RUNS` (3, rule 9); `scripts/realsite_board.py` `app_budget_ms()` | RS-PAIR-READABLE-UNSTABLE (#1707), RS-PAIR-APP-BUDGET-ARM (2026-12-06), RS-PAIR-LOOKS-REF-MOVED cut recheck (2026-12-11, batches 214-217) |
| Batch A/B (19 sites) | candidate binary vs develop binary, same page | no absolute: a "mover" is a change beyond the site's own run-to-run noise; pixel = any channel differs by > 8. A site whose capture settle was cut short is captured again, all four runs, on the pinned clock; still cut, it is NOT COMPARABLE (never a mover). Retried sites are counted in the pass summary; a cut on the candidate's runs alone is a NOTE-JUDGE (possible slowdown) even when the retry settles (not when it was the memory cap, `cut: memory`: NOT COMPARABLE only), and so is a pass where most sites are NOT COMPARABLE | `scripts/gate/stages.py` `ab_site`, `tools/site_ab/ab.py`, `scripts/capture_settle.py` | batch 17, BOARD-CUTSHORT (2026-12-11) |
| Batch A/B on replay (REPLAY-FIRST v2) | both arms replay one fixed recording set (live loads with image bodies, recorded nightly into the gate store, at most 36 h old, each HAR checked against its manifest's sha256), A, B, A, B per site, same pixel rule as the live A/B | a replay mover must reproduce: each arm identical with itself (within ≤ 0.01 %) and the arms apart (all four across > 0.05 %); an arm that varies with itself on the same bytes is ENGINE NONDETERMINISM, a NOTE-JUDGE for a plan row, never a pass. What each build requests is measured: the replay server logs every request's method, URL, compared headers by value (`tools/replay/server.py` `COMPARED_HEADERS`, `COMPARED_PREFIXES`), other header names (no values; never cookies or credentials) and a body sha256 for POST/PUT/PATCH (multipart boundary normalised); under replay HiWave computes Referer against the original URL, as live. A capture with a frame but no request log is judged live. A request the candidate made in both runs and develop in neither, or the reverse (a changed header shows as both), new missed URLs in both candidate runs, or more misses than develop in both runs (REQUESTS CHANGED), a site not comparable on replay, a site with no fresh intact recording, and every site when the batch touches `REQUEST_PATHS` are judged on the live A/B. `ab_input`: `live` (default until one side-by-side batch), `both` (live judged, replay reported), `replay` (replay judged) | `scripts/gate/replayset.py` `REQUEST_PATHS`, `MAX_AGE_H`, `request_profile`, `request_change`, `new_misses`, `verdict`; `scripts/gate/stages.py` `stage_ab`, `replay_judge_lines`, `live_sites`; `scripts/gate/config.py` `ab_input` | REPLAY-FIRST v2 (2026-12-16), after #1934's measurement (issuecomment-7762904543) |
| Batch animation leg (3 fixtures) | candidate binary vs develop binary on `fixtures/anim_gate/`, captured with `--animations --live-ms 10000 --frame-stages`, A, B, A, B (the only stage where a CSS animation runs) | RED: a candidate capture fails where develop's ran. NOTE-JUDGE: animation relayouts above develop's median x 1.25 + 5, or a different final frame while each arm's two agree. Turns, renders and build/layout/render ms are reported, not judged (the leg shares the captures lane) | `scripts/gate/anim.py` `RELAYOUT_MARGIN`, `LIVE_MS`, decided in `judge()` | ANIM-BLIND-GATES (2026-12-06) |
| WPT tier-1 sample (349 cases) | assertions, not pixels; a pixel case must also fail when its property is removed to count as proven | pass / fail / unproven | `scripts/wpt_coverage.py` | T15/T15b |
| Benchmark TREND (per develop landing) | census2x quick, Speedometer headless x3 (median), MotionMark headless, landing after landing (`tools/stress/landing_bench.sh`) | **report-only per landing and per PR** (the owner, 2026-12-17: a single dip never holds a PR or triggers a rerun). TREND row when **4 landings in a row** are each worse and the run lost **≥ 2x noise** in total, or the median of the newer half of the **last 10 landings** (≥ 8 present) is **≥ 2x noise** worse than the older half with the Theil-Sen slope down; noise: census2x 1.5 %, Speedometer 1.0 %, MotionMark 3.0 %, JetStream 2.0 %, other 2.0 % | `tools/stress/trend.py` `RUN_MIN`, `RUN_TOTAL_X`, `WINDOW`, `WINDOW_MIN`, `SLOPE_X`, `NOISE_PCT` | TEST-CADENCE (2026-12-17) |
| RS-PAIR when (TEST-CADENCE) | whether a batch runs the live pair | runs on an A/B mover or candidate-only cut (live or replay), no A/B table, a `REQUEST_PATHS` change, a member with `default_flip = true`, or `rs_pair = "always"`; otherwise skipped and covered by the nightly pair (develop vs the previous nightly) | `scripts/gate/rs_pair.py` `need_reasons`, `AB_MOVER_LOG` | TEST-CADENCE (2026-12-17) |
| Real window when (TEST-CADENCE) | which real-window set a batch runs | SMOKE (with startup) every batch; the full set x2 when the diff touches `RW_FULL_PATHS` (app, shell, viewhost, compositor, input, content thread, page protocol, presenter, text input, the driver) or cannot be read; the full set x2 nightly | `scripts/gate/stages.py` `RW_FULL_PATHS`, `scripts/gate/config.py` `rw_set` | TEST-CADENCE (2026-12-17) |
| Latency exit metric (LAT0) | the owner's hand-test logs | script-budget stops/min ≤ 1, content-thread hold p95 ≤ 50 ms, input-to-present p95 ≤ 100 ms | `trench/latency/BASELINE.md` | 11-05; p95 needs LAT1's summary line |

Rules of thumb: an absolute pixel gate is only honest where we control both sides of the
page (the chrome board). Engine correctness is gated by regression (campaign, A/B) and by
assertions (WPT). Live sites get a loose bound because their content moves.

## Release gate: third-party notices

`THIRD_PARTY_NOTICES.md` at the repository root carries the copyright and licence
notices of every third-party work in the shipped binary. It is a release gate, not a
parity threshold, and it is generated: `scripts/third_party_notices.py` writes it.

Before `develop` is promoted to `master`, and in any PR that changes `Cargo.lock`,
`third_party/`, or a file embedded with `include_str!` / `include_bytes!` that came from
somewhere else, run from the repository root:

```bash
python3 scripts/third_party_notices.py --check   # exit 1, with "missing:" / "stale:" lines, if out of date
python3 scripts/third_party_notices.py           # rewrite the file
```

Both need the crates' sources on disk (`cargo fetch`); add `--offline` to keep cargo off
the network. The crate list is `cargo tree -p hiwave-app -e normal --prefix none
--format '{p}|{l}|{r}' --target <target> --locked` for `aarch64-apple-darwin` and
`x86_64-apple-darwin`: the default-feature build of the app, without build- or
dev-dependencies. It does not describe a build with other features or of another package.

The script stops, and the release with it, on:

- a crate whose licence it has no section for. A GPL, LGPL, AGPL or SSPL licence, or no
  licence, is not added: it goes to the owner.
- a licence file below a crate's root that its `NESTED` table does not name. Read the
  file, then add a `carry` or `skip` entry.

The script cannot see works that are not crates. Chart.js, the CLDR tables, SQLite, the
Rust standard library and the code ported into the vendored Boa (sections 2 and 3 of the
file) are written by hand in the script. When code is copied or ported from another
project, anywhere in `crates/` or `third_party/`, add its notice there in the same PR;
to look for ones that were missed, search `crates/`, `third_party/`, `scripts/` and
`tools/` for "Copyright", "SPDX", "ported from", "derived from", "based on", "adapted
from", "copied from" and "taken from". Section 7 of the file says what was not verified.
