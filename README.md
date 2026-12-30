# HiWave

HiWave is a web browser for macOS. It renders pages with its own engine,
RustKit, written in Rust, and executes JavaScript on its own bytecode engine,
Striped Gorilla (`crates/sg-*`; the parser/AST still uses `boa_parser` /
`boa_ast` / `boa_interner` in `third_party/`).

Status: alpha. Latest release: V1.8.0 (2026-12-29). Work lands on `develop`
first. Licence: AGPL-3.0-or-later. Goals: [MISSION.md](MISSION.md).

## What it does

- Loads and renders web pages with RustKit: HTML parsing, CSS, layout, text,
  AVIF/raster/SVG image decoding on a shared worker pool, and GPU drawing
  through wgpu on a shared Metal device. Page script, style, layout and loading
  run on a content thread, off the window's thread.
- Connects over persistent HTTP/2 multiplexed and HTTP/1.1 keep-alive
  connection pools with a shared `Vary`-aware HTTP cache and site-partitioned
  cookies.
- Runs same-origin `<iframe>` documents and WebAssembly (via `wasmi`) in the
  macOS app by default, alongside IndexedDB, dedicated workers, Canvas 2D, and
  early AVFoundation/VideoToolbox + MSE media support.
- Draws its own UI (tabs, address bar, sidebar, panels) with RustKit.
- Blocks ads and trackers inside the engine (`hiwave-shield`, built on
  Brave's `adblock-rust`, queried lock-free in parallel). No extension needed.
  On a few sites that blank the page when ads are blocked, it also keeps one
  script from running; Settings > Shield lists them
  (`hiwave-shield/src/script_filters.rs`).
- Sends referrers with `strict-origin-when-cross-origin` by default, as
  Chrome does.
- Browser features: tabs, workspaces, the Shelf (parked tabs that age and
  fade), command palette, find in page, history, downloads, context menus,
  a local password vault (AES-256), import from Chrome and Firefox, and an
  Inspector (Elements and Console) for RustKit pages.
- Has no extension system, by design.

## What it does not do (and work in progress)

- **Video playback and loading edge cases (work in progress).** Video playback
  (AVFoundation/VideoToolbox and MediaSource Extensions stability and playback
  speed across live sites) and a few remaining page-loading edge cases on
  complex sites are still actively being worked on.
- **No DRM.** Encrypted Media Extensions are out of scope.
- **No cross-origin embedded frames.** The macOS app enables same-origin
  `<iframe>` documents by default (`HIWAVE_NESTED_CONTEXTS=1` in standalone
  engine tools); cross-origin frames are not loaded yet.
- **No JIT.** JavaScript runs in Striped Gorilla's bytecode VM interpreter, and
  WebAssembly runs on the `wasmi` interpreter. This is the main reason the
  compute speed benchmarks below trail Chrome.
- **Cookies are not saved to disk.** The app keeps cookies in memory, so they
  are gone when it quits. An encrypted on-disk store (`hiwave-profile`)
  exists but is not wired into the app yet.
- **Not on Windows or Linux.** This repository builds for macOS only.

## Test results

All runs on our test Mac (Apple Silicon). Chrome is Chrome for Testing
148.0.7778.216, pinned, run on the same Mac, unless the row says otherwise.
"Not measured" means we have no run; nothing in this table is estimated.

| Metric | HiWave | Chrome 148 | Ladybird | Same test set? | Date / develop commit |
|---|---|---|---|---|---|
| test262, our gate (all files, sloppy and strict runs, test262 pin `2e58f87`, Striped Gorilla + Intl) | 99,988 / 103,352 runs pass (96.75%) in `summary.txt`; 100,022 / 103,352 (96.78%) in `expectations.txt` (Temporal 99.94%) | not measured | not measured | n/a | 2026-12-25 / `d287fd391` |
| test262, test262.fyi rules, test262 `e4a5a93` | 51,380 / 53,999 files (95.15%) | V8 16.1.168: 52,705 / 53,999 (97.60%), from test262.fyi | no run at this revision | yes (V8 is Chrome's JS engine, not Chrome 148) | 2026-12-16 / `ad8d3e8ab` |
| test262.fyi rules, `e4a5a93`, `language/` only (core syntax and semantics) | 23,642 / 23,979 (98.59%) | V8: 23,335 / 23,979 (97.31%) | no per-directory data | yes | 2026-12-16 / `ad8d3e8ab` |
| test262.fyi rules, `e4a5a93`, all except `intl402/` | 49,404 / 50,578 (97.68%) | V8: 49,327 / 50,578 (97.53%) | no per-directory data | yes | 2026-12-16 / `ad8d3e8ab` |
| test262, test262.fyi rules, test262 `e4fbf57` | 51,211 / 53,790 files (95.21%) | not measured | LibJS: 52,958 / 53,790 (98.45%), test262.fyi run of 2026-11-10 | yes | 2026-12-16 / `ad8d3e8ab` |
| WPT, our gate (349 CSS reftests, exact-pixel rule) | 103 pass, 143 fail, 59 unproven, 25 skip, 19 error | Chrome 159 (wpt.fyi stable): 315 / 347 of these tests pass | wpt.fyi nightly: 292 / 346 pass | same tests, different runner and pass rule; not strictly comparable | 2026-12-16 / `822b990a8` |
| WPT, full suite | not measured | Chrome 159 (wpt.fyi stable): 97.2% of subtests | wpt.fyi nightly: 96.8% of subtests | no | wpt.fyi runs of 2026-12-16 |
| Speedometer 3.1, headless (higher is better) | 1.88 (median of 5) | 62.70 (median of 3, 62.69-62.82; same machine, aftermath) | not measured | yes ([runs](docs/diagnostics/2026-12-17/chrome-148-speedometer-jetstream-aftermath.json)) | 2026-12-16 / `116c462f2` |
| MotionMark 1.3.2, headless (higher is better) | no comparable score. Corrected 2026-12-25: HiWave's figure, 289.1 (median of 2, 287.9-290.2; a third run excluded for CI overlap), was taken with a smaller test frame (300x150 instead of 900x600), so it is not comparable with Chrome's; a new measurement follows | 12,068 (median of 3, 12,057-12,142; same machine, aftermath; the size of its test frame was not recorded) | not measured | no, HiWave's frame was not the suite's size ([MOTIONMARK-GAP](docs/diagnostics/2026-12-17/MOTIONMARK-GAP.md)) | 2026-12-16 / `f796aeefa` |
| JetStream 2.2 | no score: the last run stopped at `first-inspector-code-load` | 693.29 (median of 3, 689.49-697.70; a fourth run excluded for CI overlap; same machine, aftermath) | not measured | no HiWave score to compare ([runs](docs/diagnostics/2026-12-17/chrome-148-speedometer-jetstream-aftermath.json)) | 2026-12-15 / `8ad46e977` |
| Census2x, our own benchmark (100 = Chrome's speed) | 25.67 (per-run scores 25.46, 25.41, 25.48; spread 0.9%) | 100 by definition | not measured | yes | 2026-12-16 / `153990ebf` |
| Everyday tasks, replayed (home-page tasks only) | 7 / 11 | 10 / 11 | not measured | yes | 2026-12-16 / PR #1950 branch build |
| HiWave UI pages vs Chrome's rendering of them (42 page/state/size rows) | 42 / 42 rows within the pixel gate | is the reference | n/a | n/a | 2026-12-16 / `822b990a8` |
| Real-window checks (the built app driven by mouse and keyboard) | 605 / 605 pass | n/a | n/a | n/a | 2026-12-16 / `822b990a8` |
| V1.8.0 subresource load (`heavy_subresources`, median, parity-capture) | 434.6 ms, 13 TCP conns (was 912.8 ms, 90 TCP conns at `d3543f333`: -52.4% / 2.10× faster) | n/a | n/a | same harness vs pre-perf `develop` | 2026-12-29 / `9ca9415ab` |
| V1.8.0 shield burst (`shield_burst`, parity-capture) | 361.7–551.1 ms, 11–13 TCP conns (was 1,040.5 ms, 89 TCP conns at `d3543f333`: -47% to -65%) | n/a | n/a | same harness vs pre-perf `develop` | 2026-12-29 / `9ca9415ab` |
| V1.8.0 live Top-20 real-site A/B (`tools/site_ab/ab.py` vs `d3543f333`) | -12% to -28% faster on Google, Facebook, Instagram, Shopify, Apple, Weather, X, and Wikipedia (-3% to -9% on Reddit, LinkedIn, Netflix) at 0.00%–0.21% cross-arm pixel diff | n/a | n/a | A/B/A/B on same Mac | 2026-12-29 / `9ca9415ab` |
| Crate unit tests (workspace inventory on `develop`) | engine headless lib: 4,276; engine default lib: 1,277; layout 1,106; bindings 1,095; hiwave-app 441; renderer 290; net 242; http 183; js + sg-* lib 176; parity-capture 115; media 72 lib + 9 AVF; image 36; Python script guards 1,995 across 135 files | n/a | n/a | n/a | 2026-12-29 / `55deb41a1` |

Notes on the table:

- **test262.** Our gate counts each run (a file can run sloppy and strict).
  test262.fyi counts a file as passed only if every run passes; the two
  `fyi` rows apply that rule to our engine. The overall gap to V8 is almost
  entirely internationalisation: `intl402/` is 1,976 / 3,421 for HiWave and
  3,378 / 3,421 for V8. Upstream Boa, for reference, passes 51,541 / 53,999
  (95.45%) at `e4a5a93`. test262.fyi has listed Ladybird
  at 0 since 2026-11-11, so its last real run (test262 `e4fbf57`) is used and
  HiWave is counted at the same revision. Method and per-directory numbers:
  [docs/diagnostics/2026-12-16/TEST262-FYI-COUNT.md](docs/diagnostics/2026-12-16/TEST262-FYI-COUNT.md).
- **WPT.** Our gate runs 349 CSS reftests and passes a case only on an exact
  RGB match with its reference. The Chrome and Ladybird figures are wpt.fyi's
  own Linux runs of the same files. wpt.fyi's stable Chrome is 159, not 148.
  We have no full-suite WPT run.
- **Speed suites.** HiWave runs nightly through `tools/stress/run.py`. The
  Chrome figures come from
  [docs/diagnostics/2026-11-21/STRESS-TRUTH-2026-11-21.md](docs/diagnostics/2026-11-21/STRESS-TRUTH-2026-11-21.md).
  Chrome's score does not depend on our build, so it is not re-run nightly.
- **Census2x** scales what real sites do (elements, inline SVG, `<use>`) to
  twice the heaviest site in our 95-site census. Score = 100 × geometric mean
  of (Chrome ms / HiWave ms). Design:
  [docs/design/CENSUS2X_BENCH.md](docs/design/CENSUS2X_BENCH.md).
- **Everyday tasks** (`tools/everyday_tasks/`) replay recorded visits to
  popular home pages and check whether a task (search, open a story, open a
  menu) completes. Each browser replays its own recording.
- **Develop commits.** Earlier gate rows (`822b990a8`, `ad8d3e8ab`, etc.)
  were measured on the 2026-12-16 batch-236 candidate prior to the Striped
  Gorilla JS switch and V1.8.0 performance work; Speedometer, MotionMark,
  JetStream, Census2x, and WPT have not yet been re-measured on V1.8.0. V1.8.0
  performance and unit-test rows were measured on `develop` `9ca9415ab` /
  `55deb41a1` (2026-12-29).

## Build and run

macOS only. The Rust toolchain is pinned in
`rust-toolchain.toml` (1.91.0); `rustup` picks it up.

```bash
git clone https://github.com/hiwavebrowser/hiwave-macos.git
cd hiwave-macos
cargo run -p hiwave-app            # debug build; the binary is `hiwave`
cargo run -p hiwave-app --release  # optimized build
./scripts/run-rustkit.sh           # same, via a script
```

Build features of `hiwave-app`:

| Feature | Default | What it does |
|---|---|---|
| `rustkit` | on | Compatibility no-op feature (RustKit is always enabled on macOS) |
| `test-hooks` | off | Probes for the real-window checks; never in a shipped build |

Runtime switches (environment variables): `HIWAVE_CONTENT_THREAD=0`,
`HIWAVE_NESTED_CONTEXTS=1`, `HIWAVE_WEBASSEMBLY=1`, `HIWAVE_WEBSOCKET=0`.

## Tests

```bash
cargo test --workspace --no-run      # every test target must compile
cargo test -p rustkit-layout --lib   # one crate's unit suite
cargo test -p rustkit-js --tests     # JS engine integration tests
cargo fmt --all -- --check
cargo clippy --workspace -- -D warnings
for t in scripts/tests/test_*.py; do python3 "$t"; done   # script tests (needs pyyaml)
```

Pixel comparison against Chrome:

```bash
cargo build --release -p parity-capture
python3 scripts/parity_test.py                    # all cases
python3 scripts/parity_test.py --case new_tab     # one case
python3 scripts/generate_baselines.py             # regenerate Chrome baselines
```

Chrome baselines need `npm ci` in `tools/parity_oracle`. Cases are listed in
`cases/registry.json`. Gate rules are in [docs/GATES.md](docs/GATES.md).

### Agentic DevTools & Chrome Comparison (MCP / Antigravity)

For interactive, screenshot-free Chrome vs HiWave visual rendering debugging
across `DOM -> STYLE -> GEOMETRY -> PAINT` (including RustKit CSS cascade
provenance, display-list paint commands, and Striped Gorilla JS console
telemetry), use the **HiWave DevTools** Antigravity plugin and universal stdio
MCP server in the umbrella repository:
[`hiwavebrowser/hiwave/hiwave-devtools`](https://github.com/hiwavebrowser/hiwave/tree/master/hiwave-devtools).

```bash
# Build the headless engine binaries used by hiwave-devtools
cargo build -p parity-capture -p hiwave-mcp
# (Or fast opt-level 3 measurement builds)
cargo build --profile parity -p parity-capture -p hiwave-mcp
```

From a clone of [`hiwavebrowser/hiwave`](https://github.com/hiwavebrowser/hiwave):

```bash
# Install into Antigravity (~/.gemini/config/plugins/hiwave-devtools)
./hiwave-devtools/scripts/install-antigravity-plugin.sh /path/to/hiwave-macos

# Or print MCP configs for Claude Code, Claude Desktop, Cursor, Codex CLI, Gemini CLI, or VS Code
./hiwave-devtools/scripts/install-mcp.sh
```

Key MCP tools include `hiwave_compare_chrome` (one-call structured diff against
pinned Chrome 148 without screenshots), `hiwave_inspect_element`,
`hiwave_style_cascade`, `hiwave_layout_tree`, `hiwave_display_list`,
`hiwave_page_report`, `hiwave_console`, `hiwave_run_actions`, and opt-in
`hiwave_screenshot`.

## Layout

| Area | Crates |
|---|---|
| App | `hiwave-app` (entry point, event loop, IPC, UI in `src/ui/`), `hiwave-core`, `hiwave-shell` (tabs, workspaces, command palette), `hiwave-shield` and `hiwave-shield-intercept` (ad and tracker blocking), `hiwave-vault` (passwords), `hiwave-profile` (on-disk cookie store, not wired in yet), `hiwave-analytics` (local only) |
| Engine core | `rustkit-engine`, `rustkit-core`, `rustkit-common`, `rustkit-dom`, `rustkit-html`, `rustkit-css`, `rustkit-cssparser`, `rustkit-layout`, `rustkit-text` |
| Rendering | `rustkit-renderer` (wgpu), `rustkit-compositor`, `rustkit-viewhost`, `rustkit-image`, `rustkit-codecs`, `rustkit-svg`, `rustkit-canvas`, `rustkit-webgl` |
| Script and web APIs | `sg-engine`, `sg-vm`, `sg-bytecode`, `sg-builtins`, `sg-intl`, `sg-heap`, `sg-object`, `sg-store`, `sg-regexp`, `sg-bigint`, `sg-value`, `hiwave-math` (Striped Gorilla JS), `rustkit-js`, `rustkit-bindings`, `rustkit-wasm` (wasmi), `rustkit-animation`, `rustkit-worker`, `rustkit-sw`, `rustkit-idb`, `rustkit-media`, `rustkit-a11y` |
| Network | `rustkit-net`, `rustkit-http` |
| Testing and tools | `rustkit-test`, `rustkit-bench`, `rustkit-flight` (event recorder), `parity-capture`, `hiwave-mcp`, `hiwave-smoke` |

Docs and plans: [`docs/`](docs/). Superseded plans: [`docs/archive/`](docs/archive/).
Changes: [CHANGELOG.md](CHANGELOG.md) and the
[merged pull requests](https://github.com/hiwavebrowser/hiwave-macos/pulls?q=is%3Apr+is%3Amerged+base%3Adevelop).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

HiWave is licensed under the [GNU Affero General Public License v3.0 or later](LICENSE)
(AGPL-3.0-or-later). The source code is owned by Aleph Null LLC; HiWave is a
subsidiary of Aleph Null LLC. See [NOTICE](NOTICE). This covers the RustKit
engine (`crates/rustkit-*`) as well as the app.

- You may use, modify and distribute it.
- If you distribute HiWave or a modified version, you must make the complete
  corresponding source available under AGPL-3.0-or-later.
- If you run a modified version for users over a network, you must offer
  them its source (AGPL section 13).

**Earlier versions:** versions published before the move to
AGPL-3.0-or-later were released under the Mozilla Public License 2.0 and
remain available under it; in those versions the RustKit engine crates
declared the MIT licence and remain available under MIT.

**Kept on their upstream licence:** the Unicode CLDR data in
`crates/rustkit-bindings/src/likely_subtags.txt` and the CLDR tables in
`crates/rustkit-bindings/src/web_intl.js` (Unicode License v3), and the Ahem
test font in `crates/rustkit-text/tests/fixtures/` (web-platform-tests, tests
only). See NOTICE and THIRD_PARTY_NOTICES.md.

**Files under MPL-2.0:** these files contain code contributed under MPL-2.0
by an outside contributor and stay under MPL-2.0 (text in
[LICENSES/MPL-2.0.txt](LICENSES/MPL-2.0.txt)); each is marked
`SPDX-License-Identifier: MPL-2.0`. MPL-2.0 files may form part of this
AGPL-3.0-or-later larger work (MPL-2.0 section 3.3).
- `crates/hiwave-app/src/main.rs`
- `crates/hiwave-app/src/ipc/mod.rs`
- `crates/hiwave-app/src/ipc/commands.rs`
- `crates/hiwave-app/src/platform/macos.rs`
- `crates/hiwave-app/src/ui/inspector.html`
- `crates/hiwave-app/src/ui/inspector_inject.js`
- `crates/hiwave-app/src/ui/console_inject.js`
- `crates/hiwave-app/src/ui/context_menu.js`

Commercial licensing: [COMMERCIAL-LICENSE.md](COMMERCIAL-LICENSE.md).
Third-party works (Rust crates, the vendored Boa parser/AST crates, Chart.js,
Unicode CLDR data) and their licences: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## Links

[Website](https://www.hiwavebrowser.com) ·
[GitHub Sponsors](https://github.com/sponsors/hiwavebrowser) ·
[Ko-fi](https://ko-fi.com/hiwavebrowser) ·
[Twitter](https://twitter.com/hiwavebrowser)
