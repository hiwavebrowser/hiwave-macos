# Checks — what each one catches, and what it costs

Every check has to earn its slot. Rule: a check with no real catch in four weeks moves to the nightly; one with none in
eight is retired, unless it is the only thing that covers its area (say so in the last column). Whoever judges a RED
updates this table in the same PR: one more under *real* or *false*. Minutes are the median of a full run
(`gate.py timing <run dir>`).

Counts below are 2026-11-20 to 12-17, from `docs/diagnostics/2026-12-17/TEST-HARNESS-REVIEW.md`; "false" is a flake, a
config or tool error, or live-site variance.

| Check | Real | False | Minutes | Runs | Note |
|---|---|---|---|---|---|
| merge, gate 0, test builds | 2 | 3 | 11 | every batch, tip gate | the only compile of the merged tree |
| members' named tests | 1 | 4 | 0 | every batch | |
| crate suites (engine headless 19 min of it) | 3 | 2 | 28 | every batch, tip gate, pre-merge smoke | |
| app suite | 0 | 0 | 1 | once per batch (was three times), tip gate | the only run of the app's own tests |
| script and tool tests | 0 | 1 | 4 | every batch, tip gate, CI | CI runs the same on every PR |
| A/B, 19 live sites | 1 | several | 11 | every batch, tip gate | |
| animation leg | 0 | 1 | 2 | every batch, tip gate | added 12-06; the only stage where a CSS animation runs |
| WPT tier 1 | 3 | 1 | 1 | every batch, tip gate | |
| test262 | 1 | 1 | 4 | every batch, tip gate | |
| real window, SMOKE | 1 | 3 | 2 | every batch, tip gate, pre-merge smoke | |
| 26-case pixel campaign | 0 | 0 | 1 | **nightly only** (tip gate, 22:30) since 2026-12-21 | `nightly_checks = true` runs it in a batch |
| UI-page board | 0 | 1 | 2.5 | **nightly only** (tip gate, 22:30) since 2026-12-21 | `nightly_checks = true` runs it in a batch |
| real window, full set | 0 | 1 | 9 a pass | **nightly only** (02:00, two passes) since 2026-12-21 | posts `nightly-window` on the commit; `rw_set = "full"` runs it in a batch |
| RS-PAIR, live and replay | 0 | 9 | 18 | when `rs_pair.py need` asks; since 2026-12-21 only a LOADS loss on replay blocks | the LOADS half stays until the nightly 100 sites is trusted, then review it |

## Who reads the night-only results

The lead, each morning, from the statuses on develop: `tip-gate` (campaign and board among its stages) and
`nightly-window`. Neither is `success` when there is something a person must read.

The full real-window count fell from 605 to 596 on 2026-12-21, on purpose: #2102 removed the WebKit fallback, and with it
`e9_redirect_webkit` (5 checks) and the "flag off" half of `a7_no_bridge_in_content` (4). No other check went. From now on
a check that disappears holds `nightly-window` at `pending` until someone accepts it.

## Lane jobs held during a gate

Lane jobs wait for a whole gate, about 47 min. About 22 of those need it: the engine headless suite with the captures
beside it (19; gate 256 went red there when a lane job overlapped) and the real window (2-3). Releasing the lanes for
the other suites and builds would free up to 18 min a gate. Not built (2026-12-21): at one or two gates a day it does
not pay for the added complexity.
