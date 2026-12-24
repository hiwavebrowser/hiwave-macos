# DISK-LEFTOVERS: what is on disk, and what can go

2026-12-17. Inventory only: nothing was deleted. Deleting waits for the owner's approval of the SAFE list (a later
`--apply` would act on SAFE items only, after a fresh scan).

## The tool

`tools/disk/leftovers.py` (Python 3.9+, standard library, macOS / Linux / Windows). Given root folders it lists every
git clone or worktree (branch, HEAD in develop or not, PR state via `gh` or `--pr-states FILE`, dirty, idle, size),
every cargo target (size, idle), large git-ignored folders, and with `--children` every direct child folder (scratch,
old runs, old clones). Each item is SAFE, CHECK or KEEP by the rules in the script's header: KEEP covers develop /
master / main, open-PR branches, anything a live process has as its working folder or names on its command line or
environment, the DISK-SWEEP keep-list (`scripts/maint/disk_sweep.keep`: `_seed`, `gate`, `nightly`, `arm-dev`, ...),
seed and shared targets, gate state inside the 7-day retention, and the Ladybird build. Totals count each byte once
(a repo's own files and its nested target are not added twice). Tests: `tools/disk/test_leftovers.py`, run from
`scripts/tests/test_disk_leftovers_tool.py` (CI script-guards, the gate's scripts stage).

How it was run (read-only; on aftermath under `taskpolicy -b` and `nice`, from a temporary copy removed afterwards):

```bash
# MacBook
python3 tools/disk/leftovers.py ~/Repos --children ~/Repos ~/Repos/.worktrees --json macbook.json
# aftermath (no gh there: PR states from `gh pr list --state all --json headRefName,state,number` saved on the MacBook)
python3 tools/disk/leftovers.py ~/repos ~/c2x ~/grok ~/zg-measure "<gate-store>" --children ~ ~/repos ~/c2x \
    ~/repos/gate-state/artifacts --pr-states prstates.json --json aftermath.json
python3 tools/disk/leftovers.py --children "<gate-store>/runs" "<gate-store>/bank" --pr-states prstates.json --json gs.json
# Windows / Linux seats: the same, on their own roots (e.g. the P: build drive), with --pr-states or gh
```

`<gate-store>` is the gate tool's store (`$HIWAVE_GATE_STORE`).

## Totals (GB)

| Machine | SAFE | CHECK | KEEP | Scanned |
|---|---|---|---|---|
| MacBook (`~/Repos`) | **18.4** | 26.7 | 192.8 | ~238 of 239 GB |
| aftermath (`~/repos`, `~/c2x`, `~/grok`, `~/zg-measure`, gate store, home-level folders) | **20.6** | 16.4 | 432.5 | |
| Windows, Linux | the seats run it | | | |

**The plain answer: by today's rules only about 39 GB across both machines is SAFE.** Almost all the space is in
build targets that the rules keep (busy or on the keep-list) and in gate runs inside the 7-day retention. The real
reclaim is in four policy changes, each a CHECK for the lead and the owner, not a delete this tool may make:

| Policy change | Where | Frees (measured) |
|---|---|---|
| P1. Build the seed and the gate / nightly / c2x / lane targets with `CARGO_INCREMENTAL=0`, and drop `target/debug/incremental` from them | MacBook `_seed/target/debug/incremental` 90.5 GB; aftermath `gate` 21.1, `rrm-target` 23.7, `arm-dev` 15.3, `nightly` 14.4 | **~165 GB** (90 + 74) |
| P2. The c2x arm builds only `--release -p parity-capture`; its `target/debug` (deps 53.4 GB + incremental above) is never used by the c2x job | aftermath `~/c2x/arm-dev/target/debug` | **~53 GB** more |
| P3. Gate store: heavy run subdirs (bins, rs-pair, ab, camp, board work) kept 2 days instead of 7; the bank keeps the newest few | aftermath `<gate-store>/runs` (52 GB of runs are 2-7 days old), bank 10 GB SAFE already | **~50 GB** |
| P4. Prune `target/debug/deps` in the long-lived targets on the seed refresh (CLAUDE.md rule 5; deps are 37-55 GB in each aftermath target) | aftermath `gate`, `rrm-target`, `nightly` | not measured; deps that a fresh build re-creates |

None of the four touches source, open work or results: incremental caches and debug outputs are rebuilt on demand
(the cost is a slower first build after each refresh); P3 keeps logs and result files, as DISK-SWEEP already does.

## Tables (biggest 10 per verdict; `~` is the user's home)

A repo row's size includes its nested target or ignored folder, which also has its own row.

#### MacBook SAFE

| GB | kind | path | why | idle |
|---|---|---|---|---|
| 3.2 | repo | `~/Repos/.worktrees/scorecard-1103` | HEAD in origin/develop | 36 d |
| 1.2 | other | `~/Repos/.worktrees/reduce-scratch` | idle 35 days, scratch-like name | 35 d |
| 0.8 | target | `~/Repos/Arbees/target` | cargo output, idle 321 days | 322 d |
| 0.7 | repo | `~/Repos/.worktrees/ag-canvas-rec` | HEAD in origin/develop | 10 d |
| 0.4 | repo | `~/Repos/.worktrees/ag-batch67` | HEAD in origin/develop | 10 d |
| 0.4 | other | `~/Repos/.worktrees/handtest-runs` | idle 38 days, scratch-like name | 38 d |
| 0.3 | repo | `~/Repos/.worktrees/agpl-hiwave` | PR #17 merged | 30 d |
| 0.3 | repo | `~/Repos/.worktrees/macseat-objlit` | HEAD in origin/develop | 10 d |
| 0.3 | repo | `~/Repos/.worktrees/macseat-moves` | HEAD in origin/develop | 10 d |
| 0.3 | other | `~/Repos/.worktrees/z-realwindow-runs` | idle 56 days, scratch-like name | 56 d |

#### MacBook CHECK

| GB | kind | path | why | idle |
|---|---|---|---|---|
| 13.4 | repo | `~/Repos/.worktrees/trench-realsite` | HEAD not in origin/develop, no merged/closed PR | 0 d |
| 4.9 | other | `~/Repos/.worktrees/quiet-board-target` | changed in the last 3 days | 0 d |
| 1.2 | ignored | `~/Repos/openclaw/node_modules` | idle 262 days; not known to be scratch | 262 d |
| 0.8 | repo | `~/Repos/alephnull-web` | uncommitted changes | 136 d |
| 0.3 | other | `~/Repos/.worktrees/_cleanup-2026-10-22` | idle 54 days; not known to be scratch | 55 d |
| 0.3 | other | `~/Repos/claude` | idle 42 days; not known to be scratch | 43 d |
| 0.3 | repo | `~/Repos/.worktrees/umbrella-refresh` | HEAD not in origin/develop, no merged/closed PR | 31 d |
| 0.2 | repo | `~/Repos/.worktrees/devtools-hub` | HEAD not in origin/develop, no merged/closed PR | 0 d |
| 0.2 | other | `~/Repos/.worktrees/bench-compare-results` | idle 14 days; not known to be scratch | 15 d |
| 0.2 | repo | `~/Repos/.worktrees/ag-set2-pitch` | HEAD not in origin/develop, no merged/closed PR | 10 d |

#### MacBook KEEP

| GB | kind | path | why | idle |
|---|---|---|---|---|
| 135.7 | target | `~/Repos/.worktrees/_seed/target` | a running process uses it | 0 d |
| 17.3 | repo | `~/Repos/.worktrees/ladybird-bench` | keep-list (*ladybird*) | 15 d |
| 16.8 | ignored | `~/Repos/.worktrees/ladybird-bench/Build` | keep-list (*ladybird*) | 15 d |
| 13.6 | repo | `~/Repos/.worktrees/renders-private` | on main | 0 d |
| 10.2 | repo | `~/Repos/hiwave` | a running process uses it | 0 d |
| 7.8 | repo | `~/Repos/hiwave-macos` | a running process uses it | 7 d |
| 7.5 | target | `~/Repos/hiwave-macos/target` | a running process uses it | 13 d |
| 3.2 | repo | `~/Repos/Delphi` | a running process uses it | 43 d |
| 2.8 | repo | `~/Repos/openclaw` | a running process uses it | 40 d |
| 2.7 | target | `~/Repos/Delphi/target` | a running process uses it | 261 d |

#### aftermath SAFE

| GB | kind | path | why | idle |
|---|---|---|---|---|
| 4.2 | other | `<gate-store>/runs/batch206` | gate state idle 7 days, past the 7-day retention | 7 d |
| 1.7 | other | `<gate-store>/runs/batch196` | gate state idle 9 days, past the 7-day retention | 9 d |
| 1.5 | other | `<gate-store>/runs/batch197` | gate state idle 9 days, past the 7-day retention | 9 d |
| 0.4 | other | `<gate-store>/runs/batch207-try3-members` | gate state idle 7 days, past the 7-day retention | 7 d |
| 0.2 | repo | `~/grok/<seat>/hiwave-macos` | HEAD in origin/develop | 7 d |
| 0.2 | other | `<gate-store>/bank/batch206` | gate state idle 7 days, past the 7-day retention | 7 d |
| 0.2 | other | `<gate-store>/bank/batch205` | gate state idle 7 days, past the 7-day retention | 7 d |
| 0.2 | other | `<gate-store>/bank/batch204` | gate state idle 7 days, past the 7-day retention | 8 d |
| 0.2 | other | `<gate-store>/bank/batch202` | gate state idle 8 days, past the 7-day retention | 8 d |
| 0.2 | other | `<gate-store>/bank/batch203` | gate state idle 7 days, past the 7-day retention | 8 d |

#### aftermath CHECK

| GB | kind | path | why | idle |
|---|---|---|---|---|
| 5.2 | other | `~/mavf-rw` | idle 5 days; not known to be scratch | 6 d |
| 2.9 | other | `~/atlas-history` | changed in the last 3 days | 2 d |
| 0.6 | repo | `~/grok/<seat>/release-1.7.0/src` | uncommitted changes | 5 d |
| 0.3 | repo | `~/repos/.worktrees/names-chk` | HEAD not in origin/develop, no merged/closed PR | 14 d |
| 0.3 | other | `~/repos/hiwave` | idle 15 days; not known to be scratch | 16 d |
| 0.3 | other | `~/exchange-ro` | changed in the last 3 days | 3 d |
| 0.3 | repo | `~/repos/.worktrees/macseat/test262` | no develop/main ref | 29 d |
| 0.2 | repo | `~/grok/<seat>/feature-census/wpt` | no develop/main ref | 6 d |
| 0.1 | other | `~/settle189` | idle 5 days; not known to be scratch | 6 d |

#### aftermath KEEP

| GB | kind | path | why | idle |
|---|---|---|---|---|
| 105.4 | other | `~/repos/gate-state/artifacts/rrm-target` | a running process uses it | 0 d |
| 74.5 | repo | `~/c2x/arm-dev` | keep-list (arm-dev) | 3 d |
| 74.4 | target | `~/c2x/arm-dev/target` | keep-list (arm-dev) | 3 d |
| 66.9 | repo | `~/repos/.worktrees/gate` | a running process uses it | 0 d |
| 66.4 | target | `~/repos/.worktrees/gate/target` | a running process uses it | 0 d |
| 35.0 | repo | `~/repos/.worktrees/nightly` | keep-list (nightly) | 0 d |
| 34.9 | target | `~/repos/.worktrees/nightly/target` | keep-list (nightly) | 0 d |
| 22.3 | other | `~/repos/gate-state/artifacts/lane-target-1` | a running process uses it | 0 d |
| 17.1 | repo | `~/zg-measure/ladybird/src` | keep-list (*zg-measure*) | 6 d |
| 16.6 | ignored | `~/zg-measure/ladybird/src/Build` | keep-list (*ladybird*) | 6 d |

## Notes on the scan

- "A running process uses it" comes from process working folders (`lsof -d cwd`) and command lines plus environment
  (`ps -E`), so a shell or agent whose environment names a folder (for example `CARGO_TARGET_DIR`) keeps it. That is
  deliberately conservative; it is why `~/Repos/Delphi/target` (idle 261 days) shows KEEP.
- `~/Repos/.worktrees` (211 GB) is mostly one item: the seed target (136 GB, 90.5 GB of it `debug/incremental`).
  The 640 entries there are about 240 checkouts and about 400 loose files (profiles, PR bodies), a few MB in all.
- Branch state uses each checkout's own `origin/develop` ref as last fetched; a checkout that has not fetched since
  its PR merged shows CHECK, not SAFE (the error is on the safe side). With `gh`, a squash-merged or closed PR counts.
- aftermath was busy during the scan (a gate queued, 1-minute load 25-30); the scan ran at background priority.

## Second: tracked files on develop (87 MB, 4,613 files)

Lower priority: deleting tracked files shrinks a checkout, not git history (a history rewrite needs a force-push,
which is not allowed). Evidence is a search for each path and basename across the repo (code, CI, `scripts/gate`,
`tools/stress`, docs), excluding the file's own folder.

| Candidate | Size | Evidence nothing needs it | Risk |
|---|---|---|---|
| `tools/parity_oracle/node_modules/` (Playwright, pngjs, pixelmatch) | 12.9 MB, 573 files | Regenerable: `package-lock.json` is tracked and every CI job runs `npm ci` there; README and CONTRIBUTING say `npm ci` | **High until the gate runs `npm ci`**: the gate's board and RS-PAIR run `node` from the batch worktree's oracle folder with no install step. Order: gate preflight `npm ci` (offline cache), then untrack + ignore, then update THIRD_PARTY_NOTICES' generator |
| `scratch_n41/`, `scratch_n42/` (board JSON with fixes, layout dumps, one-off scripts) | 3.4 MB, 33 files | Referenced only by each other and one PR-body draft inside them | Low |
| `websuite/captures/` (8 layout + 8 perf JSON, summary) | 2.1 MB | Output of `scripts/websuite_capture.sh`; nothing reads it back (the `.ppm` files are already ignored) | Low; ignore the folder |
| `goldens/` (15 layout + 15 meta JSON) | 1.1 MB | Read only by `canary_golden_gate.sh`, `visual_regression.sh`, `capture_goldens.sh`, none of which any workflow, gate stage or script calls | Low; delete with those three scripts |
| `docs/diagnostics/census-top80.json`, `census-top80.md`, `census-top100.md` | 0.4 MB | Byte-identical copies of `docs/census/technique_census_2026-10-07.json`, `TECHNIQUE_CENSUS_2026-10-07.md`, `TECHNIQUE_CENSUS_TOP100_2026-10-07.md` | Low; repoint two doc links |
| `docs/census/CSS_PROPERTY_CENSUS_2026-10-31.{json,md}` | 0.2 MB | Superseded by the 2026-11-03 census; no reference | Low |
| `trench/realsite/interactive_runs/` | 0.2 MB | Read only by `scripts/interactive_board.py`, which nothing calls (one test imports it) | Medium: delete with the script and its test, or keep both |
| `parity-tests/repro/`, `parity-tests/probe/`, `parity-tests/bg-multilayer.html` | 0.14 MB, 80 files | Ad-hoc repro pages and scripts from the parity trench; most have no reference outside the folder | Low |
| Uncalled scripts: `live_site_smoke.sh`, `canary_golden_gate.sh`, `visual_regression.sh`, `capture_goldens.sh`, `static_suite_capture.sh`, `merge_test_module.py`, `instrument_smoke.py`, `builtins_diff.sh`, `run_repro_capture.py`, `compare_parity_runs.py`, `aiorch_local.sh`, `wpt_columns.py`, `cargo-run.mjs`, `run_parity_with_cargo_path.py`, `find_item_row.py`, `test_extract_metrics_errored.py` (not under `scripts/tests`, so nothing runs it) | 0.06 MB | No reference by name anywhere outside dated diagnostics | Low |
| `.ralph/` (an earlier autonomous-loop experiment), `.cursor/automations/` | 0.07 MB | No caller; one doc mention | Low |
| `reports/catchup/`, `docs/diagnostics/2026-11-20/test262_expectations_refresh.txt` | 0.13 MB | No reference | Low |
| `tools/parity_oracle/wasm_export_shape_probe.mjs` | 1 KB | Imports Playwright from an absolute home path on another machine; no caller | **Remove regardless**: home paths are not allowed in repo text |

Totals: about **20.6 MB** with node_modules (about 7.7 MB without it), roughly a quarter of the tracked bytes.

Keep, with the reason:

- `baselines/chrome-148/` (8.2 MB): every case folder is pinned in `cases/registry.json` except `js-ladder/01-mdn`
  (0.66 MB), which `scripts/js_ladder.py` reads; that script has no gate or CI caller, only its README. Keep it while
  the JS ladder is a tool anyone runs; it is the one weak case here. No pre-148 Chrome baselines remain on develop.
- `baselines/common/` (2.4 MB): the Noto Sans fonts are `include_bytes!`'d by two engine test files and loaded by
  `parity-reset.css`.
- `tools/parity_oracle/*_cases.json` (about 4 MB): each large one is `include_str!`'d by an engine, bindings, JS or
  renderer test.
- `docs/diagnostics/` (4.8 MB): many `*cft148.json` files are expected values read by tests; the rest record
  decisions. Only the duplicates above go.
- `trench/digest-parity-finish-line.md` (0.75 MB), plans, rulings, `PATCHES.md`, `THIRD_PARTY_NOTICES.md`,
  licences, `third_party/` source, `trench/test262/expectations.txt` (read by the test262 driver).
