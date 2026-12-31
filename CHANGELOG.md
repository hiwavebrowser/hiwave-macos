# Changelog

Changes are tracked through merged pull requests into `develop`:
<https://github.com/hiwavebrowser/hiwave-macos/pulls?q=is%3Apr+is%3Amerged>

Releases are cut by promoting `develop` to `master` and tagging the result. The
full notes for each release, with measurements and known issues, are on the
[GitHub releases page](https://github.com/hiwavebrowser/hiwave-macos/releases).
This file only summarizes them.

## [Unreleased]

Everything merged into `develop` since V1.8.0, except the repairs released
in V1.8.1. See the merged pull requests linked above.

## [V1.8.1] - 2026-12-31

V1.8.0 with repairs, the new look and the new version number.

- Look: the window, tabs, menus, panels and start page have a new design
  (#2632).
- Memory: a page that is left lets go of its videos, their data and its
  pictures, and fonts no open page uses are held to a limit (#2625).
- Video: a player taken out of the page and put back plays on (#2679, #2680).
- Icons: a page keeps its icons when a frame goes or another page loads (#2675).
- Video: a stream whose pictures come in another order than they are shown
  keeps the ones it needs, up to 4K.
- Tabs: closing the last tab unloads its page, and so does every other way a
  tab is removed (#2628). Nothing of a closed tab's page shows up afterwards.
- Web fonts: a file that several weights share (a variable font) is used for
  each of them, so bold text is bold, and the memory limit never takes a font
  that an open page declares (#2682, #2683).
- Scripts: code a page compiles from text while it is already deep in calls
  ends in an answer or an error, no longer in a crash (#2673). The same goes
  for timers and events that call themselves without end (#2688).
- Frames: a frame's module scripts come from the frame's own origin.
- Regular expressions: very long lists of alternatives compile fast (#2674).
- Sound: the sound of a video plays on while its page is busy, and stops at
  once when the page is left, closed or muted (#2703).
- YouTube: a page no longer loads more and more results or comments that nobody
  can see (#2704, #2705), and a clicked video starts by itself (#2707). It still
  starts slowly: that needs work that is not in this release.
- Scripts: a page can read the message and the stack of every error it catches;
  with some errors that ended the script (#2708).
- Scrollbars: a page's scrollbar styles are looked up once, not at every layout
  (#2700).

## [V1.8.0] - 2026-12-29

Major engine milestone: switches JavaScript execution to HiWave's own Striped
Gorilla engine, enables same-origin iframes and WebAssembly by default in the
macOS app, and lands a six-phase networking, loading, GPU/buffer reuse, frame
pacing, and media performance overhaul.

- **Striped Gorilla JS engine**: replaced the vendored Boa runtime (`boa_engine`
  / `boa_gc` / `boa_string` removed) with HiWave's own Striped Gorilla JS VM
  (`sg-*` crates), bringing test262 expectations to 100,022 / 103,352 passing
  runs (96.78%; 99,988 / 103,352 = 96.75% in the recorded summary, including
  Temporal 99.94% and Intl support) (#2583–#2586, #2589, #2592, #2593, #2607,
  #2609).
- **Networking, HTTP cache, and Shield parallelism**: persistent HTTP/2
  multiplexed + HTTP/1.1 keep-alive connection pool, singleflight TTL DNS cache,
  RFC 9111 `Vary`-aware + origin-partitioned + 304 revalidating shared HTTP
  cache, site-partitioned 180-per-site cookie jar, lock-free parallel
  `OnceLock<Arc<AdBlocker>>`, shared `document-net` runtime, and zero-base64
  script fetch delivery (#2604, #2618).
- **Critical-path loading order**: non-blocking non-matching `media` CSS,
  demand-filtered async `@font-face`, `<img loading="lazy">` with viewport
  margin, `<link rel="preconnect">`, non-blocking live subresource settling,
  frame-coalesced image relayouts, parallel same-origin iframe fetches, and
  off-thread parsing for large stylesheets (#2619, #2622).
- **GPU, memory, and frame pacing**: shared process-wide Metal GPU device,
  pooled per-frame `DrawArena` vertex/index buffers, 256 MiB VRAM LRU texture
  cache, true LRU decoded image cache with same-site VRAM sweep, reusable
  CoreGraphics glyph scratch contexts and partial-LRU font table, process-wide
  shared 2–6 thread CPU image decode pool, end-of-turn deferred paint
  coalescing, 2 s idle content-thread parking, coalesced live window resizes,
  removed 60 Hz chrome loading blur-shadow repaints, LRU live-tab cap, and
  dropped the unread `nav_event_rx` queue leak (#2601, #2605, #2606, #2616,
  #2617, #2620, #2621, #2622).
- **Media & Web platform**: AVFoundation + VideoToolbox HEVC/H.264 MSE pipeline
  with monotonic B-frame GOP decode, zero-copy `mseAppend`, zero-swizzle native
  BGRA video texture upload, shadow-DOM media discovery, AVIF image decoding,
  same-origin iframes and WebAssembly enabled by default in `hiwave-app`,
  IndexedDB 3.0, `subtle.digest`, `EventSource`, `serviceWorker.register`, dead
  key IME handling, and Chrome 148 style parity (#2598, #2602, #2610–#2615).
- **Measured speedups vs pre-perf `develop` (`d3543f333`)**: synthetic
  `heavy_subresources` 912.8 ms → 434.6 ms (-52.4%, 2.10× faster; 90 → 13 TCP
  connections) and `shield_burst` 1,040.5 ms → 361.7–551.1 ms (-47% to -65%);
  live Top-20 real-site A/B speedups of -12% to -28% across Google, Facebook,
  Instagram, Shopify, Apple, Weather, X, and Wikipedia at 0.00%–0.21% pixel
  diff.
- **Known issues still in progress**: video playback (AVFoundation/MSE stability
  and playback speed across live sites) and a few remaining page-loading edge
  cases are actively being worked on.

## [V1.7.1] - 2026-12-24

V1.7.0 with one fix and the new version number.

- Drawing: a frame with very many render passes is sent to the graphics card in
  parts (#2335).
- HiWave reports itself to sites as 1.7.1; V1.7.0 still reported 1.6.0.

## [V1.7.0] - 2026-12-12

- Faster pages: a forced layout read reuses the laid-out tree when a write did
  not change layout, and large subtrees are reused for text edits, removals
  and appends. census2x rose from about 12.7 to about 17.7.
- Smoother scrolling: off-screen gradients, shadows and shapes are culled, and
  a gradient is baked once and drawn as one quad. Scrolling yahoo misses about
  8 frames per 100 (was about 30).
- Gate and tools: captures stop runaway scripts where the app does and end at
  a memory cap; a capture whose settle was cut short is reported as not
  comparable, never as a mover.
- Engine, JavaScript, CSS, media groundwork, privacy and shell fixes from
  batches 118 to 219.

## [V1.6.0] - 2026-11-21

- Improved script parsing and memory use, including on large bundles.
- Expanded CSS transitions and SVG paint support, and improved form controls
  next to floats.
- Added initial video layout and ranged media loading.
- Updated the built-in UI parity board to Chrome for Testing 148.
- Relicensed the project under AGPL-3.0.

## [V1.5.0] - 2026-11-14

- Added dedicated workers and structured-clone messaging.
- Added Canvas 2D rasterization, including SVG drawn into a canvas.
- Sped up layout on deeply nested pages and improved hit testing for positioned
  elements.
- Improved compatibility on Reddit, DuckDuckGo, Walmart, and Bing.

## [V1.4.0] - 2026-10-24

develop promoted to master on Friday 2026-10-23 ET.

- Pages run on their own content thread (on by default): the window no longer
  waits on page script; the address bar and Stop answer while a page loads.
- HiWave Inspector: Elements and Console panels for RustKit pages, JavaScript
  error stacks, shape-only privacy.
- CSS `:has()`, `@supports`, `color-mix()`, `-webkit-line-clamp`, scoped
  shadow DOM styles; clicks reach transformed consent dialogs.
- Quiet real-site board 28/60 (V1.3.0: 27/60); campaign 26/26 at 1.1%.

## [V1.3.0] - 2026-10-12

First weekly release (develop `16f97285` promoted by #660).

- Pages scroll; Wikipedia articles render with tables and floats; github.com
  settles instead of rebuilding forever; a runaway script is stopped after 15
  seconds (was 60).
- Layout: first slice of table layout, float line wrapping, auto margins on
  flex items. SVG sprite sheets and `<use>`. `opacity` honoured as a group layer.
- Quiet real-site board 27/60 (unchanged from V1.2.0).

## [V1.2.0] - 2026-10-02

develop promoted to master at `157767f` (#439).

- JavaScript: DOM read, mutate, events and forms, plus common web globals.
- CSS: cascade layers, nesting, `light-dark()`, elliptical corners, grid
  template areas, generic font families and glyph fallback.
- Web fonts painted with their own glyphs; rustls with HTTP/2; EasyList shield.
- Builtins 26/26 at mean diff 1.107% vs Chrome 148; real-site board 27/60.

## [V1.1.0] - 2026-09-24

develop `6e508fd` promoted to master (#248), 53 merged PRs.

- Text and layout: kerning, Blink baseline seating, justify, multi-column,
  grid and flex sizing fixes.
- CSS: `!important` and `inherit`, radial-gradient sizes, rounded and
  dashed/dotted borders.
- `parity-capture --url` and the real-site board; stop, reload, back and
  forward over session history.
- Parity campaign 26/26 at 1.2566 average diff; WPT Tier-1 23/26.

## [V1.0.001] - 2025-12-31

Updated about page.

## [V1.0.0-alpha] - 2025-12-31

First public release.

[Unreleased]: https://github.com/hiwavebrowser/hiwave-macos/compare/V1.8.1...develop
[V1.8.1]: https://github.com/hiwavebrowser/hiwave-macos/releases/tag/V1.8.1
[V1.8.0]: https://github.com/hiwavebrowser/hiwave-macos/releases/tag/V1.8.0
[V1.7.1]: https://github.com/hiwavebrowser/hiwave-macos/releases/tag/V1.7.1
[V1.7.0]: https://github.com/hiwavebrowser/hiwave-macos/releases/tag/V1.7.0
[V1.6.0]: https://github.com/hiwavebrowser/hiwave-macos/releases/tag/V1.6.0
[V1.5.0]: https://github.com/hiwavebrowser/hiwave-macos/releases/tag/V1.5.0
[V1.4.0]: https://github.com/hiwavebrowser/hiwave-macos/releases/tag/V1.4.0
[V1.3.0]: https://github.com/hiwavebrowser/hiwave-macos/releases/tag/V1.3.0
[V1.2.0]: https://github.com/hiwavebrowser/hiwave-macos/releases/tag/V1.2.0
[V1.1.0]: https://github.com/hiwavebrowser/hiwave-macos/releases/tag/V1.1.0
[V1.0.001]: https://github.com/hiwavebrowser/hiwave-macos/releases/tag/V1.0.001
[V1.0.0-alpha]: https://github.com/hiwavebrowser/hiwave-macos/releases/tag/V1.0.0-alpha
