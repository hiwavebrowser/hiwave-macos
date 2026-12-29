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
      protected: Protect,        // audio, opener pair, edited form, download, dialog (6.2)
      find: FindState,           // section 4.4
  }
  ```

- A tab is in one of three states:
  - **live**: it has a `TabView`;
  - **discarded**: no view; only the URL and title are kept;
  - **never loaded**: the same as discarded, used for restored tabs.

  `TabInfo` gets `discarded: bool`, `crashed: bool` and
  `history: Vec<HistoryEntry>` with `history_index` (serde defaults), and the
  chrome shows the first two. A crashed tab is a discarded tab with a crashed
  page to show (section 7.2).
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

### 2.1 Shared session state (R2 on #1828)

One engine per tab must not mean one session per tab. Today every tab shares
the one content engine, so they share its cookie jar. Each `Engine` builds
its own network stack (`Engine::assemble` -> `ResourceLoader::with_interceptor`
-> `HttpClient::builder().cookie_store(true)`, which makes a jar of the
client's own, `rustkit-http/src/lib.rs:1058`). Left alone, a login in tab A
would not reach tab B, an OAuth popup's session cookie would never reach its
opener, and a discarded or closed tab would take its cookies with it.

**Fix (VT1).** One process-wide `CookieJar` for every content engine:

- `LoaderConfig` gets `cookie_jar: Option<Arc<CookieJar>>`; with cookies
  enabled the loader's client uses that jar (`Client::with_cookies`)
  instead of making its own. `CookieJar` is a `Mutex` inside an `Arc`, so
  page threads share it safely.
- `EngineConfig`/`EngineBuilder` get `cookie_jar(...)`, passed through in
  `Engine::assemble`. With none given, an engine keeps a jar of its own, as
  today (parity-capture, the engine tests).
- The app builds the jar once (`content_cookie_jar()`, a `OnceLock`) and
  `content_engine_builder()` hands it to every content view, so every tab,
  every popup and every view built after a discard use the same jar.
  `document.cookie` reads and writes the same jar (it goes through the
  loader).
- Test `cookies_are_shared_across_tab_views`, on both threading modes: a
  `Set-Cookie` in A is sent by B's request; after A's view is dropped (close
  or discard) a new tab still sends it. VT5 adds the popup case: a cookie the
  popup receives at the callback is sent by the opener's next request.

Inventory of the rest of the per-engine state that a session could depend
on, checked on develop `1b6b31279`:

| State | Where today | With a view per tab |
|---|---|---|
| Cookies | per `ResourceLoader` client | **shared jar, VT1** (above) |
| HTTP memory cache | per `ResourceLoader` (`MemoryCache`) | per tab; affects speed only. VT3 measures the hit-rate loss and shares it if it matters (it is keyed by URL and already `Arc`) |
| `localStorage` / `sessionStorage` | an in-memory `Map` per document (`rustkit-bindings/src/lib.rs:3120`, `:3136`) | no change: already per document and lost on reload today, so not a regression. Per-origin persistent storage shared across tabs is its own row (WEB-STORAGE-ORIGIN) |
| IndexedDB | `rustkit-idb` exists but is not exposed to pages | none |
| Service workers, HSTS, HTTP auth cache | not implemented | none; each must be process-wide when it is built (noted on the row) |
| Downloads | `DownloadManager` per engine | app-owned, VT3 (section 6.3) |
| Shield (ad blocking) | an interceptor per engine over one shared worker | no change (R2 verified) |
| Passwords and autofill | the app's vault (`hiwave-vault`) | no change |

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
4. **Release A's held input, then move focus.**
   - A gets what it would get if the user let go: for a press in progress,
     `pointercancel` (or `mouseup` at the last position for a mouse button
     with no pointer capture, as Chrome sends when a tab loses focus mid-press);
     `keyup` for each key still held; the end of any drag. The view keeps a
     small held-input record (buttons down, keys down) fed from the input it
     dispatches, so the release needs no question to the page.
   - A's composition (IME marked text) is committed, as Chrome does on blur.
   - A gets window `blur`; `document.hasFocus()` turns false in A.
   - If the address bar does not hold focus, call `B.grab_keyboard()`, restore
     B's focused element (the engine keeps it per document), and fire window
     `focus` in B; `document.hasFocus()` turns true in B. With the address bar
     focused, B gets no `focus` until the page is clicked, as in Chrome.
5. **Retarget devtools, accessibility and find.** The Inspector, if open,
   re-attaches to B. The accessibility source is swapped. The find bar takes
   B's find state (section 4.4).
6. **Raise the chrome.** `raise_raw_view_above(chrome, B)` keeps the RustKit
   chrome stacked over the new page (CH3.A3).

`handle_activate_tab` stops reporting a `next_tab` URL to navigate.
`ShowSelectedTab(id)` becomes `ActivateView(id)`, which runs the steps above.
`take_selected_tab_url`'s guard against stale selections stays: an
intervening shortcut or close still wins. `CloseTab` and `ActivateWorkspace`
use the same path. The log line becomes `Activated tab: TabId(n) (live)`
or `Activated tab: TabId(n) (loading <url>)` (a new or discarded tab), logged
where the event loop decides; `handle_activate_tab` logs `Tab selected`.

## 4. Routing

### 4.1 Input, focus and IME (active view only)

- `route_input` gains `InputRoute::Page(TabId)`, looked up in
  `TabViews.by_view`.
- Input for a view that is not active is dropped and counted at debug level.
  This can happen when an event was queued just before the switch.
- Wheel, pointer, key, IME and edit commands go only to the active view. A
  flick in tab A never lands in tab B (threads-plan 10A task 7).
- Window-level keys (Cmd+L, Cmd+W, Cmd+T and so on) do not change.
- Keyboard focus moves with the shown view (step 4 above). Input the old view
  was holding is released there (step 4), so a hidden page never keeps a
  button or key down.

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
  (`NavTarget::Tab(id)`), `TabAudioStateChanged` (section 6.2).

Commands go the other way by tab too: `ToggleTabMute` (`main.rs` ~6543)
today runs its script only when the toggled tab is the active one; with live
background tabs it goes to that tab's view, shown or not.

The chrome's URL bar, spinner and back/forward state are updated only when
the id is the active tab. The tab strip title updates for any tab. A
background tab's navigation that turns into a download (section 6.3) is
tagged the same way and never changes the active tab's chrome state.

### 4.4 Find in page (per tab)

Find is a session: the bar's open state, the query, the case option, the
match count and active index, and the highlights the find helper
(`ui/find_in_page.js`, `window.__hiwaveFind`) keeps in the page. With one
view per tab the page half is already per tab: each page's helper keeps its
own matches and index in its own realm. The app half becomes per tab too, as
in Chrome:

- `TabView` keeps `FindState { open, query, case_sensitive, count, index }`,
  updated from `FindInPageResult` for the tab the result came from (tagged
  as in 4.3).
- On switch the chrome's find bar is set from B's state: closed if B had no
  open find, or open with B's query and "i of n". A's highlights stay in A's
  document and are there when A is shown again.
- Enter or the arrows in the bar run `find_next`/`find_previous` in the shown
  view only, against that view's own helper state.
- Closing the bar clears the shown tab's highlights and its `FindState` only.

Test `find_state_follows_tab` (VT1): find "foo" in A (3 matches, index 2),
switch to B: the bar shows B's state (closed); find in B; switch back to A:
the bar shows A's query and "2 of 3", and `find_next` in A goes to 3, B's
index untouched.

### 4.5 Dialogs and prompts from hidden tabs

`alert`, `confirm`, `prompt`, a `beforeunload` prompt raised by navigation,
file pickers and permission prompts that a hidden tab raises never appear over
the shown tab. The request is held until the tab is shown and the tab strip
badges the tab meanwhile; the page's script stays blocked on the dialog, as
in Chrome. A dialog the shown tab raised and that is open when the user
switches away stays with its tab and reappears when the tab is shown again.
Test `background_dialog_waits_for_its_tab` (VT2): `alert()` in hidden A shows
nothing, badges A, and appears when A is shown.

## 5. Background tabs

A tab is a background tab when it is live but not shown. A minimised window
makes every tab a background tab. That is today's `sync_page_visibility`,
which now goes through `TabViews`.

| What | Background policy | Chrome reference |
|---|---|---|
| `document.visibilityState` / `hidden` | `'hidden'` / `true` | same |
| `visibilitychange` | fired on each change, before the first hidden turn and before the first shown frame | same |
| `setTimeout` / `setInterval` | still run; each due timer is clamped so that the page's timers fire at most once per 1000 ms per page (aligned wake); missed `setInterval` periods are not caught up: one callback per period that passed while clamped, at most one per wake | Chrome: aligned to 1 s for hidden pages; intensive throttling to 1/min after 5 min is out of scope here |
| Timers in an audible tab | not clamped while a media element plays with its sound on (`__rk.pageAudible`, from `MediaElements::audible`); clamped again once it stops. Whether Chrome keeps a short window after the sound stops is not measured yet | Chrome 148 on a real window (`docs/diagnostics/2026-12-21/hidden_tab_cft148.json`): a tab playing a WebAudio tone ran its 10 ms interval 100 times a second while hidden; silent, 1-3 times |
| `requestAnimationFrame` | not run while hidden; callbacks queue and run on the first frame after it is shown | same |
| Paint, layout for paint | none: `render()` is not called, no commit is presented | same |
| Network, fetch, WebSocket | unthrottled on the content thread (the app default). Inline mode: see below | same |
| Media | keeps playing; audio continues, video frames are decoded but not presented | same |
| CSS animations, transitions | clock advances, no frames produced | same |

The Chrome column above comes from Chrome's documented behaviour, not from
a measurement. Before VT2 writes its tests, it measures the pinned oracle
(Chrome for Testing 148.0.7778.216) with a hidden-tab fixture. The fixture
records interval callback counts over 5 s, rAF counts, the
`visibilitychange` order and timing, the same counts in a hidden tab that
plays audio, and the callbacks in the first turn after 10 minutes hidden. The
test bounds come from that measurement.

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
  **Everything a background inline page does waits for that tick**, not only
  its timers: fetch and XHR callbacks, WebSocket messages, `MessageChannel`
  tasks and promise continuations after network each wait up to 1 s per hop.
  This is a stated limit of the escape-hatch path, not the policy: the table's
  network row holds for the content thread only, and the network and
  messaging tests in section 11 run on the content thread only. Inline mode
  is not shipped; pumping network-ready turns for it is not planned.
- **Content-thread mode (the app default).** Each page thread throttles itself from its
  `visible` flag. The window just does not present a hidden view's commits.

## 6. Memory budget and discard

### 6.1 Measure first (VT3)

- `hiwave_app::memory::footprint()`: `task_info(TASK_VM_INFO).phys_footprint`.
  It is logged every 60 s with the number of live views
  (`Memory footprint: N MB, live views L, discarded D`).
- A per-view estimate: the GC live bytes plus the display list, image cache
  and layout box counts that the engine already tracks. A coarse figure is
  enough to rank tabs. On the content thread the GC figure needs a
  `PageCmd` round trip to the page thread. Inline, every engine shares the
  window thread's Boa heap, so `gc_final_live_bytes` cannot be split per tab;
  the inline estimate leaves GC bytes out and says so.
- A counter of live wakes (`LIVE_WAKE` is one process-wide slot that every
  fetch completion pokes): with background tabs on the content thread, their
  network completions wake the window thread for a harvest. Cheap, but VT3
  counts it per minute with 8 live tabs.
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
- **Order.** Least recently shown first. A tab's `last_shown` starts at the
  time it was opened, so a tab opened in the background (section 6.4) sorts
  by its open time, as Chrome orders by last active time. Never discard:
  - the active tab;
  - a tab playing audio (`tab_audio_playing`, fed by the per-tab engine
    signal below);
  - one side of a live opener/popup pair (section 9);
  - a tab whose form fields the user has edited since its last load. VT4 adds
    the engine signal: a per-document dirty bit set when the user (not
    script) changes a form control's value, checkedness or selection, cleared
    by a load; read with `PageCmd`, test `edited_form_is_not_discarded`;
  - a tab with a download in progress, until downloads are owned by the app
    (section 6.3);
  - a tab with a dialog waiting (section 4.5).

  If only protected tabs are left, the cap is exceeded and a warning is
  logged. Chrome protects the same kinds of tab.
- **The audio signal.** On macOS nothing sets `tab_audio_playing` today: the
  WebKit audio detector (`audio_detector.js`) is injected only off macOS, a
  RustKit content page's `window.ipc` posts do not reach the command
  handler, and the `TabAudioStateChanged` handler credits the active tab
  (R2 on #1828). VT2 adds an engine signal: `PageEvent::Audible { playing }`,
  sent by `MediaElements` when the set of audible elements (playing, not
  muted, volume above 0, with an audio track) goes from empty to not empty
  and back. The app tags it with the view's tab (4.3) and sets
  `tab_audio_playing[tab]`. The same signal drives the audible-timer
  exemption (section 5) and the tab strip's speaker icon. Test
  `audible_signal_is_per_tab` (VT2): audio playing in hidden A marks A, not
  the shown B; pausing it clears A.
- **Discard.**
  1. Record the URL and the scroll position. Scroll is restored on reload
     only if the reload lands on the same URL.
  2. Copy the view's back/forward history (`RustKitView.history` and its
     index) into `TabInfo.history: Vec<HistoryEntry { url, title, scroll }>`
     plus `history_index`, at most 50 entries.
  3. Drop the `TabView`, which runs the full teardown (section 7). Discard
     fires no page lifecycle events (no `beforeunload`, `pagehide`,
     `unload` or `visibilitychange`), as in Chrome.
  4. Set `TabInfo.discarded = true`.
- **Activating a discarded tab** creates a view, seeds its history from
  `TabInfo.history`, and loads the current entry. That is a reload, and the
  chrome shows the loading state. Back and Forward work as before the
  discard. After that the tab is live again.

### 6.3 Downloads

Downloads must outlive the tab that started them, as in Chrome. Today the
RustKit content path does not hand downloads to the app:
`EngineEvent::DownloadStarted` is dropped in `page_protocol.rs`, and the
`DownloadManager` is per engine (`Engine::download_manager`), so its
transfers would die with the tab's engine. `AppState::register_download`
is fed from the WebKit content path only.

- **Target (VT3).** The transfer is owned by the app: a download response is
  handed off from the page's loader to one process-wide download task (its
  own runtime, not the page's), registered with `register_download`, and
  reported to the shelf. Closing or discarding the tab does not stop it.
- **Until then** a tab with a download in progress is on the never-discard
  list (6.2), and closing it warns in the log that the transfer stops. VT1
  to VT3 behind the flag have this limit.
- A background tab's navigation that becomes a download is tagged with its
  tab (4.3) and changes no chrome state of the shown tab.

Test `download_outlives_its_tab` (VT3): a local server streams a 20 MB file
slowly; the download starts in tab A; A is closed (and, in a second case,
discarded by the cap); the file completes with the right length.

### 6.4 Tabs opened in the background

A tab opened without being selected (a future Cmd+click or middle-click on
a link, or a `target=_blank` open the user did not switch to) **loads at
once** in its own view, hidden, as Chrome does: the page is ready when the
user gets to it. It counts against the cap like any live tab. A
`window.open` from script opens its tab selected (section 9), as on the
window-open branch.

## 7. Closing a tab

0. **Lifecycle events.** Before teardown the page gets, in order: a
   `beforeunload` (its prompt is shown only if the page had a user
   activation, as in Chrome, and only while the tab is shown, section 4.5);
   `visibilitychange` to `hidden` if the tab was shown; `pagehide`
   (`persisted = false`); `unload`. They run under a 500 ms budget, then the
   view closes whatever the page is doing. `navigator.sendBeacon` calls made
   in these handlers (analytics, #1822) are handed to a process-wide sender
   and survive the view, so a page's close beacon is sent. Discard (6.2)
   fires none of these. Test `close_fires_pagehide_and_sends_the_beacon`
   (VT3).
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
  acknowledged. Dropping the `TabView` detaches the page thread and loses
  the `ContentThread` handle, so the test takes an `exited()` hook (a
  shared flag the thread sets as `run` returns) before the drop and waits on
  it before reading the allocator; otherwise it races a teardown still in
  progress.

### 7.1 Shared state audit

The risk differs by mode:

- **Content thread (the default).** Thread-locals are already per tab, since
  each tab has its own page thread. The risk is true process statics that
  several page threads use at once: cross-talk or a data race, not teardown.
  Candidates: `VIEW_REGISTRY` and the input queues (`rustkit-viewhost`), the
  media `FRAMES` table and its fallback key `{prefix}{n}` (`media.rs:1340`),
  the watchdog `SHARED` (`rustkit-js/src/control.rs:634`), the fetch
  `OnceLock`s (`script_net.rs:373`, `:1762`), `LIVE_WAKE`, and the font set
  `CURRENT` (`rustkit-text/src/webfonts.rs:951`) if it is a static rather
  than a thread-local.
- **Inline.** Every engine runs on the window thread, so per-thread state is
  shared by all tabs: `SCRIPT_STAMP` and `SCRIPT_JS` (`lib.rs:3175`,
  `:3364`), the `PARKED` and `HANDED` network answers (`script_net.rs:88`,
  `:96`; whether these are keyed by view is not yet confirmed), the font set,
  and the wgate visit summary (`lib.rs:4535` says it is shared).

Each item gets a two-view test (VT1 for fonts, VT3 for the rest), run in the
mode where it is shared, so VT3's exit is "every item tested", not "fixes for
whatever turns up":

| Item | Test |
|---|---|
| font set | `fonts_do_not_cross_tabs` |
| `SCRIPT_STAMP` / `SCRIPT_JS` | `inserted_scripts_do_not_cross_tabs`: each tab inserts a script with the same URL and different bodies; each runs its own |
| `PARKED` / `HANDED` | `network_answers_reach_their_own_tab`: two tabs fetch the same URL with different responses (local server keyed by a header); each gets its own |
| media frame key | `media_frames_do_not_cross_tabs`: a video in each tab; each tab's frames come from its own element |
| wgate summary | `wgate_visits_are_per_tab`: two tabs' visit lines carry their own view ids and counts |
| process statics (content thread) | `two_page_threads_share_no_state`: two tabs loading and dispatching input at once, 200 rounds, no cross-delivered input and no panic |

### 7.2 Crashed tabs

Today a page-thread panic unwinds (the workspace has no `panic = "abort"`)
and is noticed only by the Inspector (`page_crashed()`, read in
`devtools_panel.rs:464`). With several live tabs, a background tab whose page
thread panicked would stay frozen with no visible state, and showing it would
show its last commit forever.

- **Detection.** `TabViews` reads `page_crashed()` for every live view each
  turn (a flag read, no message).
- **Crashed state.** A crashed tab's view is dropped (its teardown, section
  7) and `TabInfo.crashed = true` is set, with its history kept as on discard.
  The tab strip marks it. Showing it shows a "This page crashed" internal
  page with a Reload button; Reload (or the reload shortcut) creates a new
  view and loads the current history entry.
- **Inline mode.** A panic there unwinds through the window thread; the
  existing catch in the inline pump (if any) decides whether the app
  survives. VT3 checks it and states the result here.
- **Not isolated.** One process means shared fate. Abort-class failures take
  down every tab and the chrome: a stack overflow past the guard page, an
  allocation failure (out of memory), a panic while panicking, and, once VT6
  shares one GPU device, a device loss that is not recovered (VT6 adds the
  recovery). This plan does not change that (threads plan, decision 4: no
  process per tab).

Test `crashed_background_tab_is_reloadable` (VT3): a test-only page command
panics A's page thread while B is shown; B keeps rendering and taking input;
A is marked crashed and its view dropped; showing A shows the crashed page;
Reload gives a live A.

## 8. Session restore

- Restored tabs start as **discarded**, with no view. This is already the
  behaviour in substance; the flag just makes it explicit.
- At startup only the active tab gets a view. It loads `initial_url` as
  today.
- The first activation of any other tab creates its view and loads it.
- Discarded state is not persisted. On restore every tab is discarded except
  the active one.
- Per-tab back/forward history (`TabInfo.history`, 6.2) is saved with the
  session and restored, as Chrome restores it: a restored tab's Back works
  after its first activation. The active tab's history is seeded the same way
  at startup.
- Crashed state is not persisted: a crashed tab restores as discarded.
- A test checks that a 10-tab restore creates exactly one view, and
  `restored_tab_keeps_its_history` checks Back after activation.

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
  `postMessage` and `popup.closed`, and the session cookie the popup gets at
  its callback, which lands because every tab shares one cookie jar
  (section 2.1). Same-origin DOM access through `opener` is rare in those
  flows; it is noted as a known gap with its own row.
- **Content-thread mode.** The same path works without change, because
  everything crosses as `PageCmd`/`PageEvent` data (threads-plan invariant
  8).

VT5 tests, besides `opener_postmessage_across_tabs` and
`popup_closed_seen_by_opener`:

- `postmessage_target_origin_mismatch_is_dropped`;
- `postmessage_uncloneable_throws_datacloneerror` (a function in the data);
- `postmessage_order_is_kept_per_pair` (100 messages, in order);
- `opener_location_set_navigates_the_other_tab` and `focus_selects_the_other_tab`;
- `close_from_the_opener_closes_the_popup_tab`;
- `noopener_and_blank_links_have_no_opener` (`window.opener === null`, the
  handle is `null` for `noopener`);
- `popup_login_cookie_reaches_the_opener` (section 2.1).

To coordinate with the window-open implementer: land `feat/window-open` as it
is. It is correct for the single view and already names this plan. VT1 then
changes `open_page_tab`'s body (a new view instead of `Navigate`), and VT5
adds `request_id`, the proxy and the routing.

## 10. Both threading modes

| Concern | Inline (`HIWAVE_CONTENT_THREAD=0`) | Content thread (app default) |
|---|---|---|
| Who builds a tab's engine | window thread, in `RustKitView::with_shield_counter` | the tab's own `page` thread |
| Background pumping | window loop, 1 s tick per background view: timers, network and messaging all wait for it (section 5) | the page thread throttles its timers only |
| Cost of N live tabs on the window | one throttled turn per background tab per second | presenting the active view only |
| Hide/show | `set_view_visible` on the engine's presenter | `WindowSurface` NSView `setHidden:` |
| Close | `PageCmd::Close` drained in place | `shutdown`, thread exits |

Every headless test in section 11 runs on both paths, the same way
`an_open_request_reaches_the_app_on_both_paths` does on the window-open
branch, except where a row says "content thread only": the network,
messaging and page-report rows, which the inline path does not deliver
(sections 1.3 and 5).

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
| `background_timers_throttled` | `setInterval(10ms)` in A, A hidden for 5 s of page clock: at most 6 callbacks (bound from the oracle); after the switch back the interval is 10 ms again |
| `background_no_raf_no_paint` | hidden A runs no rAF callbacks and presents no commits; on the first frame after the switch the queued rAF runs |
| `visibilitychange_fires` | order: `hidden` on hide; `visible` before the first shown frame |
| `input_goes_to_active_view_only` | a click queued for A's view after the switch to B reaches nobody |
| `events_tagged_by_tab` | a title change in background A renames A, not B; the URL bar is unchanged |
| `opener_postmessage_across_tabs` | A `window.open`s B; B posts `{ok:1}` to `opener`; A's handler gets it with the right `origin` and `source`; A stays live |
| `popup_closed_seen_by_opener` | closing B sets A's `handle.closed` to true |
| `close_frees_view` | 20 open/close cycles: view counts back to baseline, allocator bound holds, no page thread left |
| `discard_and_reload` | cap = 2, three tabs: the least recent is discarded (`discarded=true`, no view); activating it reloads it, and it is live again, with `history.length` kept and Back working |
| `discard_protects_audio_and_pairs` | a tab playing audio and an opener pair survive the cap |
| `restore_is_lazy` | a 10-tab restore creates one view; the first activation of each other tab creates one more |
| `fonts_do_not_cross_tabs` | two tabs with different `@font-face` sets: each draws its own (the section 7 audit) |
| `cookies_are_shared_across_tab_views` | section 2.1, both modes |
| `audible_signal_is_per_tab` | section 6.2 |
| `switch_releases_held_input` | mouse down in A (no up), a key held, then switch: A gets `pointercancel`/`mouseup` and `keyup` and window `blur`, `document.hasFocus()` false in A; B gets window `focus`; showing A again finds no button or key down |
| `find_state_follows_tab` | section 4.4 |
| `background_dialog_waits_for_its_tab` | section 4.5 |
| `background_timers_no_catch_up` | A hidden for 10 min of page clock with `setInterval(10ms)`: the first turn after showing A runs at most one callback per elapsed period clamp, not hundreds |
| `audible_tab_timers_not_throttled` | hidden A playing audio keeps its 10 ms interval (bounds from the oracle) |
| `edited_form_is_not_discarded` | section 6.2 |
| `download_outlives_its_tab` | section 6.3 |
| `discard_keeps_history` | three navigations in C, C discarded, C activated: `history.length == 3`, Back goes to the second page |
| `restored_tab_keeps_its_history` | section 8 |
| `close_fires_pagehide_and_sends_the_beacon` | section 7, step 0 |
| `crashed_background_tab_is_reloadable` | section 7.2 |
| shared-state audit tests | section 7.1 table |
| VT5 proxy tests | section 9 list |

### 11.1 Real-window scenarios

The headless views cannot test NSView layering (`setHidden:`,
`raise_raw_view_above`), first responder or IME routing. Six named
scenarios, specified in `docs/design/RW_SCENARIOS_2026-12.md` section (d),
run from the real-window seat (never from an implementer's checkout) with
`HIWAVE_VIEW_PER_TAB=1` when VT1 lands, again at VT7 with the default, and
after any VT that touches switching:

- **RW-VT-1** switch shows B's last frame with no blank or flash; the chrome
  stays above the page;
- **RW-VT-2** typing after a switch lands in B's focused field, not A's;
- **RW-VT-3** a Japanese IME composition in A, then Ctrl+Tab: committed in
  A, no marked text in B;
- **RW-VT-4** resize the window while A is hidden, then show A: no frame at
  the old size;
- **RW-VT-5** minimise and restore with 3 live tabs: `visibilitychange` in
  all, only the shown one paints;
- **RW-VT-6** popup login plus a mid-video switch on local fixtures: the
  login completes by `postMessage`, the video keeps its position, and the log
  has no `Activated tab ... loading` line for a live tab.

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
   - close drops the view;
   - held input released and window `blur`/`focus` on switch (section 3);
   - find state per tab (section 4.4);
   - one shared cookie jar for every content engine (section 2.1);
   - `ToggleTabMute` to the toggled tab's own view.

   Background views are pumped once per second but not yet clamped inside
   the engine, and there is no cap, discard or proxy yet. Tests:
   `switch_keeps_*`, `cookies_are_shared_across_tab_views`,
   `switch_releases_held_input`, `find_state_follows_tab`,
   `input_goes_to_active_view_only`, `events_tagged_by_tab`,
   `fonts_do_not_cross_tabs`, and a smoke test for close. Real window:
   RW-VT-1 to RW-VT-5 behind the flag (RW-VT-6 needs VT5).
2. **VT2: background semantics.** Includes:
   - a real `SetVisible` in the engine;
   - `visibilityState` and `visibilitychange`;
   - timer clamping and the rAF hold;
   - no paint when hidden.

   - the audible-tab exemption, no catch-up burst, dialogs held for hidden
     tabs (section 4.5);
   - the per-tab audio signal `PageEvent::Audible` (section 6.2).

   Tests: `background_*`, `visibilitychange_fires`,
   `audible_tab_timers_not_throttled`, `audible_signal_is_per_tab`. This one
   changes engine behaviour, so
   it takes the full gate.
3. **VT3: teardown and memory accounting.** Includes:
   - the `footprint()` log line;
   - per-view estimates;
   - content-thread exit on close;
   - the leak test (`close_frees_view`);
   - the section 7.1 audit tests, each item tested and fixed if it fails;
   - crashed tabs (section 7.2);
   - close lifecycle events and beacons (section 7, step 0);
   - app-owned downloads (section 6.3);
   - the measured per-tab fixed and marginal cost in this document, and the
     number of wgpu devices with 8 live tabs (which decides VT6's place).
4. **VT4: cap, budget, discard, lazy restore.** Includes:
   - `TabInfo.discarded`, `TabInfo.history` and their chrome state;
   - the LRU with protections, and the edited-form dirty bit;
   - `HIWAVE_MAX_LIVE_TABS`.

   Tests: `discard_*`, `edited_form_is_not_discarded`, `restore_is_lazy`,
   `restored_tab_keeps_its_history`.
5. **VT5: opener proxy.** Includes:
   - `request_id`;
   - `PostMessage`/`DeliverMessage`;
   - the remote `WindowProxy` on both sides, with `closed`, `close()`,
     `location` and `focus()`;
   - structured-clone data.

   Tests: the section 9 list. Real window: RW-VT-6. Full gate.
6. **VT6: one GPU device for all tabs.** One `Compositor`/wgpu device per
   process, shared by every presenter and surface. This lowers the fixed
   per-tab cost measured in VT3. It is a separate PR because it touches the
   renderer for every view, the chrome included. Exit:
   - `one_gpu_device_for_all_views`: a counter on adapter/device creation
     reads 1 with the chrome, two panels and 8 live tabs;
   - the VT3 fixed per-tab cost measured again on the same pages, with the
     drop stated;
   - the chrome board, both arms (the chrome draws through the shared
     device);
   - device-lost handling: the shared device is recreated and every view
     repaints from its last commit; test `device_loss_recovers_every_view`
     forces a loss (wgpu's `Device::destroy`) and checks each view presents
     again.

   Head start: `Compositor::share_device()` (`rustkit-compositor`) already
   shares one device across the test compositors. Its holder is a
   `OnceLock`, which cannot be reset after a loss, so the app-wide version
   needs a replaceable holder (an `RwLock<Arc<...>>`) for the device-lost
   path.
7. **VT7: default on.** Includes:
   - the flag is on by default;
   - the old `ShowSelectedTab` → `navigate_content` path is removed;
   - RW-VT-1 to RW-VT-6 run with the default;

   This needs the owner's hand test before it lands.

Order: VT1 → VT2 → VT3 → VT4 → VT7. VT5 can follow VT1 and run in parallel
with VT2 to VT4. VT6 goes after VT3. It lands before VT7 unless VT3's
measurement shows 8 live tabs well inside both the memory and the driver's
device limits; eight wgpu devices may hit driver limits before memory does,
so VT6-before-VT7 is the expected order.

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

## 14. Stated limits

- One process: abort-class failures (stack overflow past the guard, out of
  memory, an unrecovered GPU device loss) take down every tab and the chrome
  (section 7.2).
- Inline mode (`HIWAVE_CONTENT_THREAD=0`) ticks background pages at 1 s for
  everything, network included (section 5).
- Same-origin DOM access through `opener` is not supported
  (OPENER-SAME-ORIGIN-DOM).
- Until VT3, a download dies with its tab; the tab is protected from discard
  meanwhile (section 6.3).
- The HTTP memory cache is per tab until VT3 decides (section 2.1).
- `localStorage`/`sessionStorage` stay per document, as today
  (WEB-STORAGE-ORIGIN).
