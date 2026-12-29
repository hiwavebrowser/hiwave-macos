# RW-SCENARIOS: three real-window tests (plan, 2026-12-01)

The owner approved the row on 2026-12-01. It adds three tests that run in the real app window, built
on `tools/real_window/driver.py`. They run on Aftermath through gate-queue jobs (`$GATE_QUEUE_DIR`, default `~/repos/gate-state/queue`), because that
runner holds the macOS screen-recording and accessibility grants. Each test lands as its own PR on
the light gate, with Prometheus as R1. This document comes first and fixes what each test
measures, how it is timed, and its pass/report rule. (a) is built first.

## What exists, and what each test needs added

| need | today | gap |
|---|---|---|
| drive input | `hwdrive` has `click`, `scroll`, `type`, `key`, `move`, `resize`; `key`/`resize` return `req_epoch` | none for driving; timing comes from the app (below), not from `hwdrive` |
| input-to-paint time | the app measures **from the OS event's own timestamp** (`NSEvent.timestamp`, `rustkit-viewhost/src/macos.rs`) to the present of the first frame that input changed, `Presenter::measure_inputs` (`rustkit-engine/src/presenter.rs`); the info line `Input to present view= … n= p50_ms p95_ms max_ms by_kind over_100 no_frame` is written per visit (`wgate.rs`) | the per-input line is `debug!`; (a) needs it at info under `HIWAVE_TEST_HOOKS=1`, so p50/p95 per action kind and per site come from the app log without clock matching |
| replayed sites | the real-site board records `<run>/<site>/{rustkit,chrome}.har.gz` (`scripts/realsite_har.py`); `tools/replay/server.py` serves them; parity-capture reaches it with `--replay-proxy` → `LoaderConfig.replay_proxy` | **the app has no replay hook**: `tools/replay/README.md` documents `HIWAVE_REPLAY`, but nothing reads it. (a) wires `HIWAVE_REPLAY=<proxy>` to `replay_proxy`, **only in `--features test-hooks` builds** (the real-window app is `hiwave-th`), so a shipped build cannot be pointed at a proxy |
| Chrome on the same replay | `tools/replay/server.py` is also an HTTP/CONNECT proxy; `tools/replay/chrome_trace.mjs --replay` runs Chrome 148 through it | Chrome's input latency from its own trace: `EventLatency` slices (OS event timestamp to presentation), the same two ends as the app's measure |
| live documents/realms | `tools/latency/tab_cycle_views.py` counts `RustKitContentView`/`WgpuObserverLayer` with `heap <pid>` and reads RSS with `ps` | no count of live documents, JS realms or engine views; (b) adds a test-hooks log line `Live engine objects views= documents= realms= nested=` on a test-hook request, and keeps the `heap` view count as a second witness |
| per-frame present/GPU time headed | headless only: parity-capture `--frame-stages` → `stage_split`; `run.py --engine hiwave --frame-stages` is refused ("the app has no per-turn stage line yet") | (c) adds the app's per-frame `Frame stages` line (with `present_ms`) under test hooks, and GPU time per frame from the Metal command buffer's `GPUStartTime`/`GPUEndTime` (wgpu-hal's Metal backend); `run.py` then accepts `--frame-stages` with `--engine hiwave` |

## (a) RW-SITES-LATENCY: input-to-paint on replayed top sites

**Sites.** The first 10 of `websuite/realsite-top20.json`. **Recordings must be made first.** On
2026-12-01 the only `rustkit.har.gz` files on the gate Mac were walmart, netflix and yahoo (in
`gate-store/har/`); the board's run directories keep none. So step 0 records the 10 sites once,
through the existing board tool and its site list: `scripts/realsite_board.py` with
`REALSITE_ARCHIVE_INPUTS=1`. That is the approved live-site path, and it records both
`rustkit.har.gz` and `chrome.har.gz`. The recordings then live in a dated directory on Aftermath,
are named in each result, and are re-recorded only on request. A site without a recording is listed as
`not run: no recording`, not skipped silently. No live network: the app goes through the replay
proxy, and its request log is checked for any request that did not reach the proxy (that makes the
site's result invalid).

**Per site** (one check per site in the driver, profile copied from `profile-seed/`):
1. Load. The load time and the visit's first `Input to present` line are recorded.
2. Scroll three screens: `hwdrive scroll` 3 times by the window height, with 500 ms between.
3. Click one link or button: the first visible `a[href]` or `button` whose box is inside the
   viewport, taken from the page through `HIWAVE_RUSTKIT_CHROME_EVAL`. Same-document targets
   (`#…`) are preferred so the click is measured on the page, not on a navigation.
4. Type 10 characters into the first visible `input[type=text|search]` or `textarea`, if there
   is one; otherwise `not run: no field`.

**Timing.** For each input the app logs, at info under `HIWAVE_TEST_HOOKS=1`:
`Input to present seq= kind= ms= site=`. The start is the OS event's timestamp, which `hwdrive`
posts through CGEvent. The end is the present of the first frame that input changed. An input
that changed nothing has no frame and is counted as `no_frame`, not as 0 ms. Per site and kind
(scroll, click, key): n, p50, p95, max and no_frame. **Chrome for Testing 148** runs the same
replay and the same actions (Playwright drives them in a headed window, not `hwdrive`; noted).
Its numbers come from `EventLatency` in a trace, from the OS event to presentation.

**Rule.** Report-only for its first two weeks: a table per site, RustKit next to Chrome 148, and
the run's `result.json`. After that, a site whose p95 for any kind is above 100 ms (the
amendment proposed in `trench/latency/BASELINE.md`) and also above 2× Chrome's is FAIL. The board
records the numbers either way. Not a gate stage until the numbers have settled across three runs.

## (b) RW-LONG-SESSION: 20 tabs, ~100 navigations

**Script.** The same replayed sites as (a). Open 20 tabs (Cmd+T, type URL, Return) round-robin
over the sites. Then make 80 more navigations: in a tab chosen in a fixed pseudo-random order,
type a URL or follow a same-site link. Close 10 tabs (Cmd+W) and wait 10 s to settle.

**Measures.**
- RSS of the app process from `ps -o rss=` every 10 navigations; peak and end.
- At the end, the `Live engine objects` line: engine views, documents, JS realms, nested-frame
  realms. The `heap <pid>` count of `RustKitContentView` is the second witness.

**Rule.**
- Live documents and realms at the end must equal the open tabs (10) plus their frames, with a
  slack of 2. More is a leak: FAIL, with the counts by site that was ever open.
- RSS is report-only, with peak and end against the last 3 runs (`tools/latency` keeps the
  series).
- The test runs on Aftermath only, after the gate's own real-window runs.

## (c) RW-MOTIONMARK-HEADED: MotionMark in the real window, per-frame present/GPU time

**Run.** `tools/stress/run.py --suite motionmark --engine hiwave --frame-stages` with the
test-hooks app. This uses the existing headed path: it takes the lock and needs HID idle of at
least 180 s.

**Measures, per presented frame:**
- frame interval;
- `present_ms` (acquire, submit, present) from the app's `Frame stages` line, now emitted by the
  app under test hooks;
- GPU time from the Metal command buffer's `GPUStartTime`/`GPUEndTime`.

The record's `stage_split` gets the same per-test medians the headless run has (`frame_stages.py`).
A new `gpu_ms` column is added, and the headed score sits next to the headless one, so the gap
headless numbers miss is one subtraction.

**Rule.** Report-only. The output Athena needs for MOTIONMARK is the per-test medians of interval,
present and GPU time, headed against headless, from the same build.

## (d) RW-VT: one live view per tab (MULTI-VIEW-TABS, added 2026-12-10)

From `docs/plans/VIEW-PER-TAB.md` section 11.1. These check what the headless views cannot:
NSView layering (`setHidden:`, `raise_raw_view_above`), the first responder, and IME routing.
They run from the real-window seat through `~/gate-queue`, never from an implementer's
checkout. They run with `HIWAVE_VIEW_PER_TAB=1` when VT1 lands (RW-VT-6 from VT5), again at VT7
with the default, and after any VT that touches switching. Pages are local fixtures
(`fixtures/view_per_tab/`, served by `tools/replay/server.py` as static files), with no live
sites. Each scenario passes only if every check holds, and its result names the build and the log.

| id | steps | pass checks |
|---|---|---|
| RW-VT-1 | open tab A (a page with a full-height coloured background and its tab id in large text) and tab B (a different colour); switch A to B to A 20 times with Ctrl+Tab | each switch: a screen capture about 50 ms after the chrome's `activate_tab` shows the target tab's colour (screencapture itself takes ~100 ms, so 0 and 16 ms frames are not measured), a missing capture fails, never white or the other tab; the chrome strip is visible above the page in every capture; the log has `Tab view shown ... load=false` for every switch after the first two and an `Activated tab: TabId(n) (live)` line for each with no `(loading ...)` one (driver check `vt_switch_keeps_page`) |
| RW-VT-2 | A has a focused text field with "a" typed; switch to B, click B's field, type "b", switch back to A, type "c" | A's field reads "ac", B's reads "b" (read with the fixture's log probe) |
| RW-VT-3 | A has a text field; start a Japanese IME composition (kana not yet committed), then Ctrl+Tab to B | A's field holds the committed text; B's page received no `compositionstart`; with B's field focused the IME has no marked text |
| RW-VT-4 | A shown, then B shown; resize the window by 200x150; switch to A | the first frame of A after the switch is at the new size (capture compares the page's right edge to the window's); A's page logged one `resize` before that frame |
| RW-VT-5 | three live tabs (A shown); minimise the window for 3 s and restore it | each page logged `visibilitychange` hidden then visible (A) or nothing new (B, C stay hidden); only A presented frames in the minimised and restored intervals (`Input to present`/frame lines by view id) |
| RW-VT-6 | opener fixture plays a local video and opens a login popup fixture with `window.open`; the popup's "Sign in" posts `{token}` to `opener` and closes itself; meanwhile switch to a third tab at video time ~5 s and back after 3 s | the opener shows "signed in" (log probe), and its next request to the fixture server carries the session cookie the popup received (server log); the popup tab is gone and the opener's `popup.closed` is true; the video's `currentTime` after switching back is at least 7 s (it kept playing); no `Activated tab ... loading` line for the opener or the third tab |

## Order and PRs

1. This plan (docs only).
2. **(a)**:
   - the `HIWAVE_REPLAY` → `replay_proxy` wiring under test hooks;
   - the per-input info line;
   - the driver checks;
   - the Chrome side from `chrome_trace.mjs`;
   - one Aftermath run in the PR.
3. **(b)**: the `Live engine objects` line and the session script.
4. **(c)**: the app's `Frame stages` line, GPU time, and `run.py --engine hiwave --frame-stages`.
5. **(d)**: the `fixtures/view_per_tab/` pages and the six RW-VT driver scripts, with the
   VIEW-PER-TAB VT1 PR (RW-VT-6 with VT5).

Each runs through the gate queue (`$GATE_QUEUE_DIR`, default `~/repos/gate-state/queue`) on Aftermath as a job (a `.cmd` file the runner executes), so
the gate's own jobs keep the queue order. None of them is a gate stage yet.
