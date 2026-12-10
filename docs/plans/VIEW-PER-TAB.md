# View per tab (MULTI-VIEW-TABS)

Status: plan, for R1 and R2. No code yet.
Row: MULTI-VIEW-TABS in `trench/z/PLAN-z.md`.
Decision (2026-12-09): each tab gets its own live page view.

Prior art: the threads plan already lists this as M5 ("one retained view per
tab") and M6 ("one page thread per tab, cap active + 7"). The cap in decision
3 of `docs/design/THREADS_PLAN_2026-10.md` was approved on 2026-10-13. This
plan takes M5 now, on both threading modes, and keeps M6's cap as the default.

## 1. Today

Line numbers are for develop at `1b6b31279`.

### 1.1 One content view for every tab

- `main.rs:3396` creates one `RustKitView` (`with_shield_counter`) and wraps
  it as `UnifiedContentWebView::RustKit(Arc<_>)`. About 80 call sites in the
  event loop use `content_for_events`.
- Tab switch:
  1. The chrome sends `ActivateTab`.
  2. `ipc/commands.rs:400` (`handle_activate_tab`) sets the shell's active
     tab, logs `Activated tab: TabId(n), navigating to <url>` and sets
     `tab_to_show`.
  3. `main.rs:1272` posts `UserEvent::ShowSelectedTab(id)`.
  4. `main.rs:4574` calls `navigate_content(url)` on the one view.

  So every switch is a full reload. Scroll position, form values, JS state
  and media position are lost.
- `ActivateWorkspace` (`main.rs:1350`) and `CloseTab` (`main.rs:1261`) also
  navigate that one view to the next active tab.
- Page events are pinned to the active tab: `take_chrome_updates`
  (`main.rs:4534`) feeds `UpdateActiveTabUrl` and `UpdateTitle`, and those
  write whichever tab is active (`main.rs:4688`).
- Navigation history lives in the view (`RustKitView.history`). So does zoom
  (`zoom_level`), with a per-tab copy in `AppState.tab_zoom_levels`.
- Session restore (`state.rs:1224`, `load_workspace_state`) restores the
  shell's tabs. Only the active tab's URL is loaded (`main.rs:3387` and
  `:3727`); the other tabs load when they are first selected. That is
  already lazy.

### 1.2 The engine already supports several views

- `Engine` (`rustkit-engine/src/lib.rs:4209`) holds
  `views: HashMap<EngineViewId, ViewState>`. `ViewState`, through
  `DocState`, owns the `Rc<Document>`, the `LayoutBox` tree, the
  `Arc<DisplayList>`, `DomBindings` (the Boa realm) and `MediaElements`.
  Iframes are already extra views in that map.
- The app already runs several engines in one process: the chrome, the
  shelf, the Inspector and the content page each build their own
  `RustKitView` and `Engine`. So two page engines side by side are not new.
  What is new is two *web* pages, each with network, timers and media.
- `PageCmd::SetVisible` (`page_protocol.rs:105`) exists, but the app sends it
  only when the window is minimised (`sync_page_visibility`, `main.rs:717`).
  The only effect is that the content thread gives up the exact timer wait.
  Timers and rAF still run. `document.visibilityState` is hard-coded to
  `'visible'` (`rustkit-bindings/src/web_document.js:38`), and no
  `visibilitychange` event is ever fired.
- The viewhost can hide a view: `ViewHost::set_visible` calls `setHidden:`
  (`rustkit-viewhost/src/macos.rs:1608`), and the engine exposes
  `set_view_visible` (`lib.rs:9737`).
- Teardown:
  1. `RustKitView::drop` (`webview_rustkit.rs:1513`) cancels the load.
  2. On the inline path it sends `PageCmd::Close`, which calls
     `engine.destroy_view` (`lib.rs:5068`). That removes the document,
     bindings, layout, media, image and commit entries, and the presenter
     view. On the content thread, `ContentThread::shutdown` sends Close and
     detaches the thread.
  3. Nobody has checked that a dropped view frees everything.

### 1.3 Threading modes

The shipped app runs the content thread: `default_content_thread_on`
(`main.rs:3136`) sets `HIWAVE_CONTENT_THREAD=1` when the variable is unset.
The engine's own default stays off, so parity-capture and the engine tests
keep the inline path. `HIWAVE_CONTENT_THREAD=0` is the app's escape hatch.

- **Content thread (the app's default).** There is one `page` thread per
  view (`ContentThread::spawn`). Its engine and current-thread tokio runtime
  pump themselves. The window owns a `WindowSurface` (NSView, GPU surface,
  presenter) and draws the newest `FrameCommit` in `present_latest`. The
  page's chrome updates (URL, title, loading) reach the window only on this
  path.
- **Inline (`HIWAVE_CONTENT_THREAD=0`).** Each `RustKitView` builds its own
  `Engine` on the window thread. `submit` drains the `PageEndpoint` in place.
  Loads advance in slices (`step_load`), and `process_events` runs one
  `PumpLive` turn. Every live page in this mode costs window-thread time.
  `take_chrome_updates` returns nothing here today (the events are dropped),
  so per-tab event tagging (4.3) applies to the content-thread path; the
  inline path keeps its current behaviour for titles and URLs.

### 1.4 Input, focus, IME, resize, paint

- The NSView's own handlers push input and IME events into the process-wide
  viewhost queue, tagged with the `ViewId` (`rustkit-viewhost/src/macos.rs`).
- At `MainEventsCleared` the loop calls `drain_input()` and `route_input`
  (`main.rs:815`). Anything that is not the chrome or a panel is treated as
  *the* page (`InputRoute::Page`).
- Resize: `apply_layout` (`main.rs:1132`) calls `set_bounds_internal` on the
  one view.
- Paint: the loop calls `process_events` and then `render` on every wake.
  There is no display link.

### 1.5 Memory accounting

- The app does no memory accounting: no `phys_footprint`, no budget and no
  RSS log line.
- #1803 (IDLE-GROWTH, landing in batch 205) fixed an idle tab growing about
  4 MB/s. The cause was a host-turn script compiled on every turn. Its tests
  (`rustkit-js/tests/host_turn_retention.rs`,
  `rustkit-bindings/tests/idle_turn_retention.rs`) count live heap bytes with
  a counting `#[global_allocator]`. The leak tests below reuse that pattern.
- `rustkit_js::gc_final_live_bytes()` reports the GC heap after a forced
  collect.
- Each `Presenter` and each `WindowSurface` calls `Compositor::new()`, which
  creates its own wgpu instance, adapter and device. So every tab with a view
  also carries a GPU device. That is the main per-tab fixed cost to measure
  (VT3) and then share (VT6).

### 1.6 window.open (`feat/window-open`, local branch, not pushed)

- The engine queues `OpenRequest { url, opener: bool, initiator }`. A request
  needs a user activation and consumes it.
- The app drains the queue with `RustKitView::take_open_requests()` and calls
  `open_page_tab(state, url) -> bool` (`main.rs:2685` on that branch). That
  creates a tab and then `Navigate`s the shared view, so the opener's
  document is unloaded.
- On the JS side, `window.open` returns a stub. Its `location` setters and
  `close()` act only within the current script turn, and its `postMessage`
  does nothing. `window.opener` on the new page is always `null`
  (`web_platform.js:105`).

## 2. Ownership model

- `AppState` keeps a plain tab model: `TabInfo`, which has no engine handle
  and stays serialisable.
- The window loop owns a new `TabViews` table:

  ```rust
  struct TabViews {
      live: HashMap<TabId, TabView>,
      by_view: HashMap<rustkit_viewhost::ViewId, TabId>, // input routing
      active: Option<TabId>,
      lru: VecDeque<TabId>,                              // most recent first
  }
  struct TabView {
      view: Rc<RustKitView>,     // window-thread object in both modes
      opener: Option<OpenerLink>,
      last_shown: Instant,
      protected: Protect,        // audio, opener pair, edited form (section 6)
  }
  ```

- A tab is in one of three states:
  - **live**: it has a `TabView`;
  - **discarded**: no view; only the URL and title are kept;
  - **never loaded**: the same as discarded, used for restored tabs.

  `TabInfo` gets `discarded: bool` (serde default false), and the chrome
  shows it.
- The `content_for_events` singleton becomes `tab_views.active_view()`.
  Every call site that means "the page the user sees" (URL bar, back and
  forward, reload, stop, zoom, find, devtools, context menu, accessibility,
  shield stats) goes through it. Call sites that mean "this page" (its
  events) use the view they came from (section 4).
- `RustKitView` stays the unit: one view, one `Engine`, as today. It already
  works in both threading modes. VT6 moves the tabs onto one shared GPU
  device. It does not move them onto one shared `Engine`: an `Engine` is not
  `Send`, so with the content thread each tab needs its own engine on its own
  thread anyway.

## 3. Attach and detach on switch

All views stay subviews of the window's content view, at the same frame.
Only the active view is shown.

Switching from tab A to tab B:

1. **Show B.**
   - If B is discarded, create its view, then navigate it to its URL.
   - Otherwise call `B.set_bounds_internal(current content rect)` if the rect
     changed while B was hidden.
   - Then `setHidden:NO`, `B.set_page_visible(true)`, and present B's newest
     frame at once. B's last commit is retained (threads-plan invariant 11),
     so the switch draws without waiting for a layout.
2. **Hide A.** Call `A.set_page_visible(false)`, then `setHidden:YES`. B is
   shown first so the window never shows an empty frame.
3. **Bring the chrome up to date from B's view.** That covers the URL, the
   title, back/forward state, loading, zoom and shield count. B's `zoom_level`
   is the source and `tab_zoom_levels` is synced from it.
4. **Move focus.**
   - If the address bar does not hold focus, call `B.grab_keyboard()`.
   - Then restore B's focused element, which the engine already keeps per
     document.
   - A's composition (IME marked text) is committed on blur, as Chrome does.
5. **Retarget devtools and accessibility.** The Inspector, if open,
   re-attaches to B. The accessibility source is swapped.
6. **Raise the chrome.** `raise_raw_view_above(chrome, B)` keeps the RustKit
   chrome stacked over the new page (CH3.A3).

`handle_activate_tab` stops reporting a `next_tab` URL to navigate.
`ShowSelectedTab(id)` becomes `ActivateView(id)`, which runs the steps above.
`take_selected_tab_url`'s guard against stale selections stays: an
intervening shortcut or close still wins. `CloseTab` and `ActivateWorkspace`
use the same path. The log line becomes
`Activated tab: TabId(n) (live|discarded -> loading <url>)`.

## 4. Routing

### 4.1 Input, focus and IME (active view only)

- `route_input` gains `InputRoute::Page(TabId)`, looked up in
  `TabViews.by_view`.
- Input for a view that is not active is dropped and counted at debug level.
  This can happen when an event was queued just before the switch.
- Wheel, pointer, key, IME and edit commands go only to the active view. A
  flick in tab A never lands in tab B (threads-plan 10A task 7).
- Window-level keys (Cmd+L, Cmd+W, Cmd+T and so on) do not change.
- Keyboard focus moves with the shown view (step 4 above).

### 4.2 Resize

- `apply_layout` resizes the active view at once.
- Hidden views get their bounds recorded and applied when they are next
  shown. Laying out N background pages on every drag of the window edge
  would multiply the cost of a resize by N.
- `innerWidth` in a background tab is therefore stale until it is shown.
  Chrome resizes background tabs, but lazily. A test pins the visible rule:
  the page gets its `resize` event before its first frame after the switch.

### 4.3 Page events (from every live view)

Every per-turn harvest that `MainEventsCleared` does for the content page
runs for each live view and is tagged with that view's `TabId`:

- chrome updates (URL, title, loading, finished visit);
- script navigations;
- open requests;
- IPC and internal reads;
- the console.

The `UserEvent`s that today mean "the active tab" gain a tab id:

- `UpdateTitle`, `UpdateActiveTabUrl` (renamed `UpdateTabUrl`),
  `SetLoading`, `RecordVisit`, `NavigationStateChanged`, `Navigate`
  (`NavTarget::Tab(id)`).

The chrome's URL bar, spinner and back/forward state are updated only when
the id is the active tab. The tab strip title updates for any tab.

## 5. Background tabs

A tab is a background tab when it is live but not shown. A minimised window
makes every tab a background tab. That is today's `sync_page_visibility`,
which now goes through `TabViews`.

| What | Background policy | Chrome reference |
|---|---|---|
| `document.visibilityState` / `hidden` | `'hidden'` / `true` | same |
| `visibilitychange` | fired on each change, before the first hidden turn and before the first shown frame | same |
| `setTimeout` / `setInterval` | still run; each due timer is clamped so that the page's timers fire at most once per 1000 ms per page (aligned wake) | Chrome: aligned to 1 s for hidden pages; intensive throttling to 1/min after 5 min is out of scope here |
| `requestAnimationFrame` | not run while hidden; callbacks queue and run on the first frame after it is shown | same |
| Paint, layout for paint | none: `render()` is not called, no commit is presented | same |
| Network, fetch, WebSocket | unthrottled | same |
| Media | keeps playing; audio continues, video frames are decoded but not presented | same |
| CSS animations, transitions | clock advances, no frames produced | same |

The Chrome column above comes from Chrome's documented behaviour, not from
a measurement. Before VT2 writes its tests, it measures the pinned oracle
(Chrome for Testing 148.0.7778.216) with a hidden-tab fixture. The fixture
records interval callback counts over 5 s, rAF counts, and the
`visibilitychange` order and timing. The test bounds come from that
measurement.

Implementation:

- **Engine.** `PageCmd::SetVisible` becomes real.
  - `DocState` gets `visible: bool`. The bindings read it for
    `visibilityState` and fire `visibilitychange`.
  - `pump_live_real` gets a `hidden` mode: rAF is not advanced, and the timer
    advance is limited to one batch per 1000 ms of page clock.
  - Both threading modes share this, because it sits under `PageCmd`.
- **Inline mode (`HIWAVE_CONTENT_THREAD=0`).** The loop calls `process_events()` on the active view
  every wake, as today. Background views run on a 1 s tick: `live_wake` takes
  the earliest of the active view's next timer and the next background tick.
  A busy background page can still hold the window thread for one turn. The
  existing 5 s background stop (threads plan, decision 1) bounds that turn.
- **Content-thread mode (the app default).** Each page thread throttles itself from its
  `visible` flag. The window just does not present a hidden view's commits.

## 6. Memory budget and discard

### 6.1 Measure first (VT3)

- `hiwave_app::memory::footprint()`: `task_info(TASK_VM_INFO).phys_footprint`.
  It is logged every 60 s with the number of live views
  (`Memory footprint: N MB, live views L, discarded D`).
- A per-view estimate: the GC live bytes plus the display list, image cache
  and layout box counts that the engine already tracks. A coarse figure is
  enough to rank tabs.
- The fixed cost of one view (engine, wgpu device, surface) is measured on
  the blank page. The marginal cost is measured on the board's heaviest
  pages.

### 6.2 Policy (VT4)

- **Cap.** At most `N` live views, counting the active one. The default is
  `N = 8`: active + 7, as approved for M6. It is configurable with
  `HIWAVE_MAX_LIVE_TABS`, and later in Settings.
- **Budget.** None in VT4 (decided 2026-12-09). VT3 measures the per-tab
  footprint; a budget `B` (discard the least recently shown background tab,
  one per 60 s tick, while `phys_footprint` is above `B`) is proposed from
  that data in its own change, with the number justified by the measurement.
- **Order.** Least recently shown first. Never discard:
  - the active tab;
  - a tab playing audio (`tab_audio_playing`);
  - one side of a live opener/popup pair (section 9);
  - a tab whose form fields the user has edited since its last load.

  If only protected tabs are left, the cap is exceeded and a warning is
  logged. Chrome protects the same kinds of tab.
- **Discard.**
  1. Record the URL and the scroll position. Scroll is restored on reload
     only if the reload lands on the same URL.
  2. Drop the `TabView`, which runs the full teardown (section 7).
  3. Set `TabInfo.discarded = true`.
- **Activating a discarded tab** creates a view and navigates it to the
  tab's URL. That is a reload, and the chrome shows the loading state. After
  that the tab is live again.

## 7. Closing a tab

1. Remove the tab from `TabViews`, then drop the `Rc<RustKitView>`. The
   `Drop` path described in 1.2 runs.
2. With the content thread, `ContentThread::shutdown` must end `run` and the
   thread must exit. That is unverified today, and VT3 adds a test for it.
3. Close every opener link that names the tab. The other side sees
   `closed == true` and `opener == null` (section 9).
4. Media players are destroyed through `PlayerLink::drop`.

The leak test (VT3) opens and closes 20 tabs on a fixed page with timers,
images, a font and a media element. It asserts:

- the live-view count returns to its start value in `Engine.views`, the
  viewhost `VIEW_REGISTRY` and the media `FRAMES` table;
- live heap bytes, counted by a test `#[global_allocator]` as in #1803, stay
  within a bound of the first-cycle baseline (no growth slope);
- with the content thread, no `page` thread is left after the close is
  acknowledged.

Process-wide per-thread state is shared by every engine on the window
thread. VT1 audits each item with a two-view test, and VT3 adds teardown
checks for the ones that hold memory:

- `SCRIPT_STAMP` and `SCRIPT_JS` (`lib.rs:3175`, `:3364`);
- the `PARKED` and `HANDED` network answers (`script_net.rs:88`, `:96`;
  whether these are keyed by view is not yet confirmed);
- the installed web-font set `CURRENT` (`rustkit-text/src/webfonts.rs:951`);
  two tabs with different `@font-face` sets must not draw each other's
  fonts;
- the media fallback frame key `{prefix}{n}` (`media.rs:1340`), which may
  not be unique across views;
- the wgate visit summary, which `lib.rs:4535` already says is shared.

## 8. Session restore

- Restored tabs start as **discarded**, with no view. This is already the
  behaviour in substance; the flag just makes it explicit.
- At startup only the active tab gets a view. It loads `initial_url` as
  today.
- The first activation of any other tab creates its view and loads it.
- Discarded state is not persisted. On restore every tab is discarded except
  the active one.
- A test checks that a 10-tab restore creates exactly one view.

## 9. window.open and the opener

The `feat/window-open` interface stays. It is extended:

- `OpenRequest` gets `request_id: u64`, unique per engine view. The JS stub
  that `window.open` returns keeps it.
- `open_page_tab(state, url)` becomes
  `open_page_tab(state, url, opener: Option<OpenerLink>) -> Option<TabId>`.
  The new tab is created live and active, with its own view. **The opener's
  view is not touched.** VT1 delivers this part on its own: the opener
  survives because it keeps its view.
- `OpenerLink { opener_tab: TabId, request_id: u64, origin: String }`.
  `TabViews` keeps the link on both sides.

The windows talk through the app. Two tabs never share a JS realm: they are
separate `Engine`s, and with the content thread they are on separate
threads. So the `WindowProxy` across them is a *remote* proxy. It has the
cross-origin `WindowProxy` surface, even when both pages share an origin:

| Member | On the popup's `window.opener` | On the handle `window.open` returned |
|---|---|---|
| `postMessage(data, targetOrigin)` | routed to the opener's view | routed to the popup's view |
| `closed` | true once the opener's tab is closed | true once the popup's tab is closed |
| `close()` | no effect (not script-opened) | closes the popup tab |
| `location` (set, `replace`, `assign`) | navigates the opener's tab | navigates the popup's tab |
| `focus()` | activates the opener's tab | activates the popup's tab |
| same-origin DOM access (`opener.document`) | not supported, throws `SecurityError` | same |

- **postMessage path.**
  1. The page calls the proxy.
  2. The engine emits `PageEvent::PostMessage { to: request_id or opener, data, target_origin, source_origin }`.
  3. The app looks up the other tab and sends it
     `PageCmd::DeliverMessage { data, origin, source: ProxyRef }`.
  4. The target engine checks `targetOrigin`, then fires `message` on its
     window with `event.source` set to its proxy for the sender.
- **Data.** The data crosses as structured-clone data. The first version
  supports JSON-compatible values plus `undefined`, `Date`, `RegExp`,
  `Map`, `Set` and typed arrays. Anything else throws `DataCloneError`.
  Transferables are out of scope.
- **Delivery.** Messages are queued in send order per pair. A message to a
  discarded or closed tab is dropped. Pair members are protected from
  discard, so this only happens after a close.
- **Liveness.** `closed` is pushed to the other side when a tab closes, so
  login popups that poll `popup.closed` see it.
- **What this covers.** The OAuth and payment popup flows on the board use
  `postMessage` and `popup.closed`. Same-origin DOM access through `opener`
  is rare in those flows; it is noted as a known gap with its own row.
- **Content-thread mode.** The same path works without change, because
  everything crosses as `PageCmd`/`PageEvent` data (threads-plan invariant
  8).

To coordinate with the window-open implementer: land `feat/window-open` as it
is. It is correct for the single view and already names this plan. VT1 then
changes `open_page_tab`'s body (a new view instead of `Navigate`), and VT5
adds `request_id`, the proxy and the routing.

## 10. Both threading modes

| Concern | Inline (`HIWAVE_CONTENT_THREAD=0`) | Content thread (app default) |
|---|---|---|
| Who builds a tab's engine | window thread, in `RustKitView::with_shield_counter` | the tab's own `page` thread |
| Background pumping | window loop, 1 s tick per background view | the page thread throttles itself |
| Cost of N live tabs on the window | one throttled turn per background tab per second | presenting the active view only |
| Hide/show | `set_view_visible` on the engine's presenter | `WindowSurface` NSView `setHidden:` |
| Close | `PageCmd::Close` drained in place | `shutdown`, thread exits |

Every headless test in section 11 runs on both paths, the same way
`an_open_request_reaches_the_app_on_both_paths` does on the window-open
branch.

## 11. Test plan

All tests are headless and live in `crates/hiwave-app`. They extend the
`close_tab_tests` fixture (`App::with_tabs(n)`, `HeadlessChrome`) with a
`TabViews` built from `RustKitView::headless`. Each test names its suite:
the app crate, which runs three times in the batch gate.

| Test | Checks |
|---|---|
| `switch_keeps_scroll` | scroll tab A to y=1200, switch to B and back: `scrollY == 1200`, no load started |
| `switch_keeps_form_value` | type into an input in A, switch, switch back: the value is kept, focus is restored |
| `switch_keeps_js_state` | `window.counter = 41` in A, switch and back, then `++counter` gives 42 and the navigation id is unchanged |
| `background_timers_throttled` | `setInterval(10ms)` in A, A hidden for 5 s of page clock: at most 6 callbacks; after the switch back the interval is 10 ms again |
| `background_no_raf_no_paint` | hidden A runs no rAF callbacks and presents no commits; on the first frame after the switch the queued rAF runs |
| `visibilitychange_fires` | order: `hidden` on hide; `visible` before the first shown frame |
| `input_goes_to_active_view_only` | a click queued for A's view after the switch to B reaches nobody |
| `events_tagged_by_tab` | a title change in background A renames A, not B; the URL bar is unchanged |
| `opener_postmessage_across_tabs` | A `window.open`s B; B posts `{ok:1}` to `opener`; A's handler gets it with the right `origin` and `source`; A stays live |
| `popup_closed_seen_by_opener` | closing B sets A's `handle.closed` to true |
| `close_frees_view` | 20 open/close cycles: view counts back to baseline, allocator bound holds, no page thread left |
| `discard_and_reload` | cap = 2, three tabs: the least recent is discarded (`discarded=true`, no view); activating it reloads it, and it is live again |
| `discard_protects_audio_and_pairs` | a tab playing audio and an opener pair survive the cap |
| `restore_is_lazy` | a 10-tab restore creates one view; the first activation of each other tab creates one more |
| `fonts_do_not_cross_tabs` | two tabs with different `@font-face` sets: each draws its own (the section 7 audit) |

A real-window scenario is added to `docs/design/RW_SCENARIOS_2026-12.md`:
log in on a site in a popup, switch tabs mid-video, and check that nothing
reloads. It runs from the real-window seat, not from an implementer.

## 12. PR breakdown

Each PR leaves develop shippable. VT1 to VT6 sit behind
`HIWAVE_VIEW_PER_TAB=1`, which is off by default. VT7 turns it on.

1. **VT1: two live views, switch between them.** The smallest change that
   gives the result. It includes:
   - `TabViews`, lazy view creation on first activation, and show/hide on
     switch;
   - `InputRoute::Page(TabId)`;
   - events tagged by tab;
   - `open_page_tab` creates a view instead of navigating the shared one;
   - close drops the view.

   Background views are pumped once per second but not yet clamped inside
   the engine, and there is no cap, discard or proxy yet. Tests:
   `switch_keeps_*`, `input_goes_to_active_view_only`,
   `events_tagged_by_tab`, `fonts_do_not_cross_tabs`, and a smoke test for
   close.
2. **VT2: background semantics.** Includes:
   - a real `SetVisible` in the engine;
   - `visibilityState` and `visibilitychange`;
   - timer clamping and the rAF hold;
   - no paint when hidden.

   Tests: `background_*`, `visibilitychange_fires`. This one changes engine
   behaviour, so it takes the full gate.
3. **VT3: teardown and memory accounting.** Includes:
   - the `footprint()` log line;
   - per-view estimates;
   - content-thread exit on close;
   - the leak test (`close_frees_view`);
   - fixes for whatever the audit in section 7 turns up;
   - the measured per-tab fixed and marginal cost in this document.
4. **VT4: cap, budget, discard, lazy restore.** Includes:
   - `TabInfo.discarded` and its chrome state;
   - the LRU with protections;
   - `HIWAVE_MAX_LIVE_TABS`.

   Tests: `discard_*`, `restore_is_lazy`.
5. **VT5: opener proxy.** Includes:
   - `request_id`;
   - `PostMessage`/`DeliverMessage`;
   - the remote `WindowProxy` on both sides, with `closed`, `close()`,
     `location` and `focus()`;
   - structured-clone data.

   Tests: `opener_postmessage_across_tabs`, `popup_closed_seen_by_opener`.
   Full gate.
6. **VT6: one GPU device for all tabs.** One `Compositor`/wgpu device per
   process, shared by every presenter and surface. This lowers the fixed
   per-tab cost measured in VT3. It is a separate PR because it touches the
   renderer for every view, the chrome included.
7. **VT7: default on.** Includes:
   - the flag is on by default;
   - the old `ShowSelectedTab` → `navigate_content` path is removed;
   - the real-window scenario is run;
   - the `Activated tab` log line is updated.

   This needs the owner's hand test before it lands.

Order: VT1 → VT2 → VT3 → VT4 → VT7. VT5 can follow VT1 and run in parallel
with VT2 to VT4. VT6 can go in any time after VT3, but it should land before
VT7 if VT3 shows the per-tab GPU cost is large.

## 13. Decisions (2026-12-09)

1. **Live-tab cap:** active + 7 (`N = 8`), configurable with
   `HIWAVE_MAX_LIVE_TABS`.
2. **Memory budget:** none until VT3 has measured the per-tab footprint.
   A number is then proposed from that data.
3. **Flag:** `HIWAVE_VIEW_PER_TAB` stays off by default through VT6; VT7
   turns it on after the hand test.
4. **Same-origin `opener.document`:** not supported. It is tracked as its own
   plan row (OPENER-SAME-ORIGIN-DOM).
5. **Background resize:** bounds are applied when the tab is shown
   (section 4.2).
