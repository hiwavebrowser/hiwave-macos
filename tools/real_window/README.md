# Real-window driver (macOS)

Runs checks against the **built HiWave app**, in its real window, with nobody
at the Mac. The headless engine tests and `parity-capture` do not go through
the app's event loop, its chrome WebViews or AppKit; this does.

```
python3 tools/real_window/driver.py --app <path to the hiwave binary> [--checks h1,h1_slow] [--out DIR]
python3 tools/real_window/driver.py --list
```

Build the app from the worktree you are testing and pass that binary. The
driver prints its path and sha256 and writes them to `result.json`.

The `a4_*` checks (the RustKit shelf, Inspector and settings) read the panel
probe, which is compiled into debug builds and into a release build only
with `cargo build --release -p hiwave-app --features test-hooks`; on a
binary without it they report `NOT RUN`. The probe reports shapes only (box,
match count, `checked`, value length), never text or values. The driver
starts the app with `HIWAVE_TEST_HOOKS=1`, which lets it run
`HIWAVE_RUSTKIT_CHROME_EVAL` and log chrome IPC bodies; a RustKit panel's IPC
is logged as its `cmd` and size only, always.

`m1_cmd_w_after_clicks` clicks tabs where the chrome says they are (T38):
it runs `M1_TABS_JS` in the chrome, which posts the tab strip's box and each
tab's id, box, active flag and block/close button boxes (no titles, no URLs)
whenever they change. The check clicks a background tab's title left of its
buttons and the active tab's close button. Until T38 it swept the strip's
row from x=232, and every tab's block button (left of its close button,
clickable while transparent) came first, so the step was `NOT RUN`
(Trace #243). Without the report (the WebKit chrome) the check is `NOT RUN`.

## Which chrome

The RustKit chrome (chrome.html, the shelf, the Inspector and the settings
page as RustKit views) is the app's sole chrome backend on macOS (the WRY
WebKit fallback and `HIWAVE_RUSTKIT_CHROME=0` escape hatch have been retired);
the app logs `Chrome: RustKit` at startup.

## What a run does

For each check it starts a fresh app on a throwaway profile, restored on one
page from `pages/` served by a local fixture server, and asserts on:

- **the fixture server's request log**: which requests the app made and when
  (a page reports what its scripts did by fetching `/beacon?<name>`);
- **the app's log**;
- **the window's pixels**: `screencapture -l <window id>`, then counts of the
  flat colours the pages are made of;
- after **real input**: `hwdrive` posts HID events (move, press, release,
  wheel, keys) at the window and resizes it through Accessibility.

The app's profile is isolated by setting `HOME` for the app process only (it
reads its data directory from `$HOME`), so the person's tabs, history and
vault are not read or written. The first launch lets the app write its own
`workspace_state.json`; the driver only swaps the tab URL in it. That
first-run profile is kept as `profile-seed/` in the output directory and
copied back before every check, so a check never starts on what an earlier
check saved (settings, the vault, the focus blocklist).

## Results

Every assertion ends as `PASS`, `FAIL` or `NOT RUN`. `NOT RUN` names what the
seat lacks and is never counted as a pass. Exit code: `0` all passed, `1` at
least one failed, `3` none failed but some did not run, `2` the driver could
not run. `--out` gets `result.json` (assertions and the full request log),
one `<check>.app.log` per check and the captured frames.

A `FAIL` from a known engine gap (driver.py `KNOWN_GAPS`) stays a `FAIL` and
still sets exit code `1`, but it is labelled so it is not read as a regression:
its detail starts `A8-blocked (...)`, its `result.json` row has
`"blocked_by": "A8"` (every row has the field, `null` when unlabelled),
`tally.blocked` counts them per gap, and the summary line reads
`FAIL 3 (1 A8-blocked)`. The table is empty today: its one entry, b11's
"the sidebar shows a Settings item", was dropped once A8 gave the RustKit
chrome an Accessibility tree and b11 passed on the real path (#1678). When a
labelled assertion passes, its detail says to drop the entry.

## Recording a pass (`--record`)

```
python3 tools/real_window/driver.py --app <hiwave> --record --record-label batch33
```

screen-records the whole run with `screencapture -v -x -C -k` (pointer and
clicks shown) into `~/Library/Logs/hiwave/recordings/`, named
`<YYYYmmdd-HHMMSS>-<label>-<checks>.mov`, where `<checks>` is `all` for the
full set, the check names for up to three, else `<n>checks-<hash>`. The
directory is outside the checkout on purpose (the repo is public);
`--record-dir` inside the checkout is refused (exit 2).

SIGTERM and SIGHUP end every run, recorded or not, so the driver's
`finally` closes the app. A further one of those signals during that
cleanup is ignored, so a recording can finish stopping. The recording also
stops when the run ends, when a check raises, and at `--record-max-s`
(default 2 h) so a wedged run does not record for ever. A `kill -9` of the
driver can leave `screencapture` running; stop it with
`pkill -INT -x screencapture`. A recording is the whole display. Leave the
file where the driver wrote it; do not attach it to a pull request, an
issue, or a message. The run then gets `record` assertions: the
recording covered the whole run, `screencapture` exited 0, the .mov exists,
plays and has a video track (`hwdrive movie`, AVFoundation, no grant), and
its length is within 5 s or 10% of the run. They are in `result.json`, with
the path under `recording`. Without the Screen Recording grant or with the
screen locked, `record` is `NOT RUN` and nothing is started.

Cadence (owner, 11-06): one recorded full pass a week, Friday after the last
batch with the seat idle; Atlas names the file in the Monday digest. Not
every batch.

## What needs what

| part | needs |
|---|---|
| request-log and app-log assertions | nothing |
| frames | Screen Recording grant, screen unlocked |
| `--record` | Screen Recording grant, screen unlocked |
| move, click, wheel, keys | Accessibility grant, screen unlocked |
| resize | Accessibility grant, screen unlocked |
| `hwdrive find` (elements of the chrome and settings WebViews by their accessible text or role) | Accessibility grant |
| `hwdrive focused` (the app's focused element: role, title, box) | Accessibility grant |

The grants belong to the program that starts the driver (the terminal, or
the program a launchd job runs), not to the script. `hwdrive request`, run by
hand at the Mac, makes macOS show its prompts and list that program in
System Settings > Privacy & Security. `hwdrive preflight` prints what the
seat has. With the screen locked, posted events go to the login window and a
window capture fails, so input and frames cannot run on a locked Mac whatever
the grants.

Input moves the real pointer and brings the app to the front for the length
of a run (about a minute for all checks).

## Checks

| check | hand-test item | page | needs input |
|---|---|---|---|
| `h1` | H1 late content | `h1_late.html`: a tick a second for 8 s, a fetch and an image started after the load | no |
| `h1_slow` | H1 | `h1_slow.html`: a 200 ms tick, then one request held for 3 s | no |
| `dl1_links` | downloads | `dl1_links.html`: a `download` link and a link answered with an attachment, saved into the throwaway profile's Downloads folder | yes |
| `dl2_files` | downloads | `dl2_link.html`: a revoked `blob:` URL, a hostile name, a 200 MB file, a file in a new tab | yes |
| `dl2_ends` | downloads | `dl2_link.html`: Cancel, a lost connection, quitting while one runs | yes |
| `dl3_direct` | direct media link | `dl2_link.html`, then `fixtures/media/color-steps.mp4` opened as a page | yes |
| `dt1_types` | direct links | `dt1_link.html`: a text file, an image, and a zip in this tab and a new one | yes |
| `h2` | H2 resize | `h2_resize.html`: a 200x100 px box and a 50% box | resize |
| `h3` | H3 hover and press | `h3_hover.html`: one viewport-sized target with `:hover` and `:active` | yes |
| `h4` | H4 images | `h4_images.html`: five flat-colour images | no |
| `h4_slow` | H4 | `h4_slow.html`: a 200 ms tick, then one image held for 3 s | no |
| `h6` | H6 scroll | `h6_scroll.html`: three 1500 px bands | yes |
| `h6_extent` | H6 scroll | `h6_extent.html`: three 1500 px bands overflowing a `height: 100%` html, body and wrapper; script scrolls to the end | no |
| `h8` | H8 error page | `h8_error.html`, which the server answers with 403: its script and its image | no |
| `h16_click_nav` | H14, H16 navigation from a loaded page | `h16_a.html` (red) to `h16_b.html` (green): the user's click on a link, and four routes the page starts itself (`link.click()`, `location.href = url`, a submit button's `click()`, `form.submit()`) | the link click only |
| `h19_spin` | H19 a script that does not end (ebay hang, 2026-10-08) | `h19_spin.html`: a script inside nested `forEach` callbacks that would run for hours; the engine must stop it at the app's 30 s live stop (#1612: the 15 s load budget only decides whether a script starts) and log `Script stopped at the live stop source=inline#1`; the check reads that line, not the first `Navigation finished` (the RustKit chrome's own load writes one too) | no |
| `vt_minimise_restore` | VT2 minimise and restore, view per tab off (#2128) | `vt_minimise.html`: `hwdrive minimize` (Accessibility) for about 3 s; the page hears `visibilitychange`, a 10 ms interval runs on 1 s wakes, no animation frame runs, a fetch made while hidden completes; restored, a frame within 500 ms and the interval at full rate | yes, and Accessibility |
| `vt_hide_show` | VT2 hide and show the app, view per tab off (#2128) | `vt_minimise.html`: `hwdrive hide` (NSRunningApplication, as Cmd+H and "Show All"); hidden, the page hears `visibilitychange` and stays hidden; shown again without the focus, and again from the Dock, a frame within 500 ms and the interval at full rate; minimised, hiding and showing the app leaves the page hidden | yes, and Accessibility |
| `i0a_script` | I0(a) the window stays usable: a script that does not end | `i0a_spin.html`: ticks after the load; when the driver says so, a timer callback starts a loop that would run for hours | controls only |
| `i0a_layout` | I0(a): very expensive layout | `i0a_layout.html?n=150`: 3000 wrapping flex items, every one resized each 700 ms | controls only |
| `i0a_nav` | I0(a): repeated navigation while loading | `i0a_nav.html?n=1` to `?n=5`: each visit starts the next, then meets a script held 1.5 s and an image held 3 s | controls only |
| `i0a_close` | I0(a): closing a busy tab | `i0a_spin.html`, then Cmd+W | yes |
| `e4_contextmenu` | CH2.E4 right press | `e4_mouse.html?words`: `contextmenu` (button 2) reaches the page and the native menu opens (`hwdrive menus`); Escape closes it | yes |
| `e4_contextmenu_prevented` | CH2.E4 | `e4_mouse.html?words&prevent`: the page cancels it, no menu, the release is an `auxclick` | yes |
| `e4_dblclick_selects_word` | CH2.E4 click count | `e4_mouse.html?words`: `hwdrive dblclick`; `dblclick` with detail 2 finds "bravo" selected | yes |
| `e4_drag` | CH2.E4 | `hwdrive drag`: `pointermove` with `buttons` 1 | yes |
| `e4_cursor_hand` | CH2.E4 CSS cursor | `e4_mouse.html`: `hwdrive cursor` reads the system cursor: hand over the link, left-right over `ew-resize`, arrow in the title bar | yes |
| `e4_tooltip` | CH2.E4 `title` | the link's `title` is the view's tooltip (debug log) and a tooltip window shows after a rest | yes |
| `e9_redirect` | CH2.E9 redirect | `e9_start` redirects to `e9_final.html`: the saved tab holds the committed URL and the title | no |
| `w1_websocket` | WEBSOCKET | `w1_websocket.html` opens a socket to its own server: the subprotocol, an echo of text and bytes, a message that wakes the idle page, and a close with 1001 when the page navigates | no |
| `a7_no_bridge_in_content` | CH3.A7 | `a7_bridge.html`: the page sees no `window.ipc` / `window.hiwaveChrome`, while the RustKit chrome keeps its bridge | no |
| `e4_chrome_tab` | CH2.E4, RustKit chrome (the default) | hand over a chrome tab; a right press on it reaches chrome.html's handler (Tab Actions panel in the saved frame), no native menu | yes |
| `e19_icon_hover` | CH2.E19 | `e19_icon_hover.html`: an inline svg icon filled red, green by `#b:hover svg path`; the frame at rest, under the pointer, and off the button | yes |
| `e22_focus_ring` | CH2.E22 | `e22_focus_ring.html`: the chrome's toolbar row before and after a click in the address bar (its `:focus-within` accent border); a field bordered red, green by `#f:focus`, before and after Tab from the page's blank half | yes |
| `b11_settings_save` | CH2.B11 Save Settings | `e9_final.html`; the sidebar's Settings, the 'Sidebar Open on Startup' toggle and Save Settings, found by `hwdrive find` (Accessibility) and clicked; asserts settings.json changed and that the page said 'Settings saved!' only when it was written | yes, and Accessibility |
| `a8_settings_keyboard` | CH3.A8 keyboard-only Settings | `e9_final.html`; Cmd+L, then Tab until `hwdrive focused` (the app's AXFocusedUIElement) is the sidebar's Settings button, Shift-Tab back and Tab again, then Space; asserts the focused element follows each key and the settings window opens | yes, and Accessibility |

### The I0(a) checks

Each of the four makes a page misbehave and asks whether the person still has
control. There are three fixture pages for the four checks: `i0a_script` and
`i0a_close` both use `i0a_spin.html`. `i0a_script` also asks that a request
the page made in the turn its script was stopped in is still answered to it. Two measures, reported apart:

- **The stall log** (needs nothing from the seat). The driver starts the app
  with `HIWAVE_STALL_LOG=1`; a helper thread in the app then posts a ping to
  the window's event loop every 100 ms and logs `Window thread holding ms=N`
  and `Window thread held ms=N` for any ping that waited 200 ms or more
  (`crates/hiwave-app/src/window_stall.rs`). While a ping waits, a click, a
  key, a scroll or a resize waits too. A hold can be up to 100 ms longer than
  the figure. With the flag on the loop wakes ten times a second, so the other
  checks leave it off.
- **The controls** (input, unlocked screen): a resize, Cmd+T and, in
  `i0a_close`, Cmd+W, each answered within 200 ms. The resize comes first,
  because Cmd+T loads the start page into the one content view.
  `i0a_script` and `i0a_nav` leave out Cmd+T: the check goes on to ask the
  spinning page to tick, answer its request and stay green (i0a_script) or
  the five pages to load and leave (i0a_nav). A resize is answered when the
  window server shows the new size, as `hwdrive resize` times it itself
  (`ack_ms` in its JSON line; it polls every 2 ms for up to 2 s, `null` if
  the size never arrives); the subprocess's wall time is reported beside it.
  hwdrive also prints `req_epoch`, the wall-clock time of its request, and
  the driver times the page view's first `relayout cause=resize` in the app
  log from it (the page view is the one the fixture URL was loaded into).
  In `i0a_layout` that frame is asserted against the same 200 ms; in the
  others the page's thread is knowingly held (a runaway script, a load in
  progress: LAT15/LAT17), and it is reported for information only. A key
  shortcut is answered when the app writes its line (`New tab - navigating
  to start page`, `Closed tab`), timed by that line's own UTC stamp from
  `hwdrive key`'s `req_epoch` (the key-down); only lines stamped after the
  key-down count, and an hwdrive without `req_epoch` fails the check. Until
  T37 the driver timed the whole subprocess plus its own 100 ms log poll,
  and i0a_close flipped 308 → 157 ms between runs with no change. The
  page's stop in `i0a_script` is the content thread's (`Script stopped at the
  script budget source=timers`); the window thread is not held while it
  spins. The resize checks first ran on 2026-11-09 (T36, on develop
  0a13dfb4). A quiet stall log is not a pass for any of these: a loop that
  turns can still draw nothing.

Timers a page sets during its load are run by the load itself, so
`i0a_spin.html` waits for the driver's word (a beacon answered with `spin`)
before it starts. Stop, tab switch and scrolling another tab are not driven
yet: the app has one content view, so there is no other tab to scroll.

Pages use targets that fill the viewport or flat colours counted over the
whole frame, so no check depends on where the content view sits inside the
window.

## Status (2026-10-05)

Run so far only on a seat with **no grants and a locked screen**: the
request-log and app-log assertions have run; `hwdrive`'s `preflight` and
`window` have run. **Nothing that posts an event, resizes the window or
captures a frame has been executed once**: `hwdrive move/click/press/release/
scroll/key/type/resize/activate/request`, the driver's `frame()` and every
assertion on pixels. Expect to fix things the first time they run.

Limits: one display scale seen (1x); the app is started as a bare binary, not
a bundle; one window; the fixture is plain HTTP on 127.0.0.1.

## Retired from per-batch (2026-12-01)

The owner approved trimming the per-batch real window (2026-12-01). A batch now runs the **smoke set**, one pass of the
11 checks in `scripts/gate/rw_smoke.txt` (gate config `rw_set = "smoke"`, about 3 min), and the **full suite** (all
64 checks, two passes) runs **nightly on Aftermath** through its queue runner, outside batches, and posts any failure.

Why: in 99 full passes over batches 60-158 the per-batch full suite's only non-blocked FAILs were `i0a_close` and
`i0a_layout` (batch 71, input timing), and the flakes `h2` (FLK-RW-SIDEPANEL-RESIZE) and `e3_cut_copy` (pasteboard);
`b11_settings_save` has always been A8-blocked. Two passes cost about 19 minutes a batch. The smoke set keeps pointer,
scroll, click-navigation, keyboard, focus, resize, context-menu, redirect and busy-page coverage, and the two checks
that did catch something; everything else is still run every night.

Moved to nightly (53 checks):

- `a2`: `a2_chrome_boots`, `a2_chrome_navigate`, `a2_chrome_typed_url`
- `a3`: `a3_passthrough_click`, `a3_dropdown_over_page`, `a3_cmd_l_from_page`, `a3_resize`
- `a3b`: `a3b_context_menu_over_page`, `a3b_unlisted_popup_over_page`
- `a3c`: `a3c_shadow_over_page`, `a3c_rounded_corner`, `a3c_find_dims_page`, `a3c_chrome_band`
- `a4`: `a4_shelf`, `a4_inspector`, `a4_settings`, `a4_private`
- `a6`: `a6_url_log`
- `a7`: `a7_no_bridge_in_content`
- `a8`: `a8_settings_keyboard`
- `b11`: `b11_settings_save`
- `e12`: `e12_input_select_all`
- `e19`: `e19_icon_hover`
- `e3`: `e3_dead_key`, `e3_dead_key_no_field`, `e3_paste`, `e3_cut_copy`, `e3_undo`, `e3_space_bar`, `e3_cmd_key_to_page`, `e3_chrome_paste_url`
- `e4`: `e4_contextmenu_prevented`, `e4_dblclick_selects_word`, `e4_drag`, `e4_cursor_hand`, `e4_tooltip`, `e4_chrome_tab`
- `e6b`: `e6b_select_over_page`
- `h1`: `h1`, `h1_slow`
- `h4`: `h4`, `h4_slow`
- `h6`: `h6_extent`
- `h8`: `h8`
- `i0a`: `i0a_nav`
- `m1`: `m1_cmd_w_repeat`, `m1_cmd_w_after_clicks`
- `m1d`: `m1d_tab_shortcuts`, `m1d_page_keeps_cmd_digits`, `m1d_cmd_l_while_loading`
- `m1e`: `m1e_page_keeps_cmd_l`
- `m1f`: `m1f_escape_stops_with_sidebar`
- `m1g`: `m1g_cmd_l_slow_listener`
