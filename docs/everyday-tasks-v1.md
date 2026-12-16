# EVERYDAY-TASKS v1: design and task list

Status: GO from the lead (2026-12-16) with the defaults below. The build follows in separate PRs. Report-only at first: the table is published nightly, and nothing gates on it.

## What it answers

Can a person do the ordinary things on the board's top 20 sites in HiWave, as they can in Chrome 148? How quickly does the page answer while they do?
- **Pass or fail is the metric.** Each task has an objective check: an element appears, the URL changes, text is present, the scroll reaches the bottom, or a media element's `currentTime` advances. Pixels are never the check.
- **Responsiveness is reported beside it, against Chrome 148 doing the same task:**
  - input to the next presented frame;
  - dropped frames during scroll.
- **Wall-clock is report-only.**

## Design

1. **The task list** is data (`tools/everyday_tasks/tasks.json`, in the build PR): site, start URL, steps, pass check, and which legs run it. The steps are abstract: `click(selector)`, `type(selector, text)`, `key(name)`, `scroll(to_end | px)`, `back`, `forward`, `new_tab_from(selector)`, `switch_tab`, `wait_for(selector)`. One file drives both browsers.
2. **Replay leg** (deterministic, nightly, headless). This leg decides pass or fail.
   - Each browser replays its own recording of the task through develop's `tools/replay/server.py`, as the board does: `rustkit.har.gz` and `chrome.har.gz`.
   - HiWave runs as parity-capture with `--actions`.
   - Chrome 148 runs as Playwright with `routeFromHAR`.
   - The pass check is one JS expression evaluated in the page after the steps. Both browsers evaluate the same text.
3. **Recording** (weekly; see decision D1).
   - Each task is run once live in each browser, with the HAR recorded: HiWave with `--dump-har`, Chrome with Playwright `recordHar`.
   - It uses the board's per-host pacing and site list, and recordings stay on aftermath.
   - A task whose replay misses a request is "not comparable", never a fail. The miss list is kept.
4. **Real-window leg** (aftermath, nightly, under the real-window lock, HID idle ≥180 s, never touching dialogs).
   - It reuses `tools/real_window/driver.py`'s launch, profile, hwdrive input and lock.
   - The same steps run as real HID input: clicks, wheel, keys, Cmd+[ / Cmd+].
   - It measures responsiveness only. A real-window pass signal comes from the app log (navigation finished, view switched, no reload), so it is a cross-check, not the metric.
5. **Input to next frame (HiWave):** the app's existing `Input to present` lines (LAT1c: native event time to the present of the first changed frame), per task window.
   - **Chrome:** a CDP trace (`tools/replay/chrome_trace.mjs`), EventLatency per input. Chrome runs headed under the same lock and at the same window size.
6. **Dropped frames during scroll (HiWave):** a new app log line is needed, `Scroll frames view=N vsync=… presented=… dropped=…`: vsync intervals in a wheel gesture that had no present while the scroll offset was still moving.
   - That is an app change, its own small tier:full PR (row SCROLL-FRAMES). Until it lands the column reads `n/a (SCROLL-FRAMES)`.
   - **Chrome:** dropped frames from the same trace, over the same gesture.
7. **parity-capture gaps the replay leg needs:** `scroll` (wheel deltas through the engine's wheel path, not `scrollTo`), `type` (one key event per character), `back` / `forward` (the engine's history), and the second-tab steps (a real-window-only task).
   - This is a tooling-crate change with tests.
   - `eval` is used only for the pass check, never to drive the page.
8. **Output:** one table per nightly, appended to the nightly summary. Columns: task / HiWave pass / Chrome pass / input-to-frame p95 HiWave vs Chrome / dropped frames HiWave vs Chrome / note (not comparable, expected-fail, oracle blocked).
   - Every run also writes JSON with every number and the Chrome build that produced it.
   - Logs carry shapes, never page text, typed values or URLs with queries.
9. **Missing-result alarm,** as #1933: a task row with no result for either browser, or a leg that did not run, is an alarm line in the nightly summary, never silence. Expected-fail rows are labelled, not dropped.
10. **Order of PRs:**
    1. this design (light);
    2. the parity-capture steps, the replay runner, the table and its tests (light; Chrome first on every task);
    3. SCROLL-FRAMES (full);
    4. the real-window leg;
    5. nightly wiring and the alarm, with a config receipt first.

## Decisions for the lead (each with the default I take if there is no answer by the next check)

- **D1, recording task pages live.**
  - The issue: the board loads each site's home page only. Tasks also open a search result, an article or a product, so recording them loads in-site pages live beyond what the board loads today. CLAUDE.md makes loading live sites beyond the approved lists Pete's call.
  - The lead is asking Pete. Build as if yes; until his answer is relayed, only the tasks that stay on the recorded home page run: menus, suggestions, scroll, log-in fields, play. The navigating tasks show `not run (D1)`.
- **D2, how the real-window leg loads pages.**
  - The issue: the app has no replay hook, so the real window would load live.
  - Decided: add `HIWAVE_REPLAY_PROXY` behind the `test-hooks` feature, so the real-window leg replays the same recordings and is deterministic. The reader is compiled only with `test-hooks`: a shipped build does not contain it at all.
- **D3, expected fails (decided).** Video play is expected to fail today: media-avf is off by default and `play()` rejects. It stays a counted fail, labelled `expected-fail (media)`, so the day it passes shows.

## Task list (30 tasks, all 20 board sites)

Legs: R = replay (pass or fail), W = real window (responsiveness). "Home" is the recorded home page. "No submit" means a field is filled with a fixed non-credential string, its value length is checked, and nothing is sent. Selectors are fixed against the recordings in the build PR; the check here is the contract.

| # | Site | Task | Pass check | Legs | Notes |
|---|---|---|---|---|---|
| 1 | google | Type `weather` in the search box | a suggestion list with ≥1 visible option | R W | suggestions are recorded per keystroke URL |
| 2 | google | Search `web browser` (Enter) | URL path `/search`, ≥5 result headings | R W | D1 |
| 3 | bing | Type `rust` in the search box | a suggestion list with ≥1 visible option | R W | |
| 4 | bing | Search `rust language` (Enter), open the first result | URL leaves bing.com, a document with text commits | R W | D1 |
| 5 | wikipedia | Open the article and scroll to the end with the wheel | `scrollY + innerHeight ≥ scrollHeight − 2`, footer in view | R W | dropped frames measured here |
| 6 | wikipedia | Follow an in-article link, then Back | back on the article URL, scroll position restored within 50 px | R W | D1 |
| 7 | youtube | Open the first video from home | URL `/watch?v=`, a `<video>` element present | R W | D1 |
| 8 | youtube | Play that video | `video.currentTime` advances ≥1 s within 10 s | R W | expected-fail (media) |
| 9 | cnn | Open the first headline from home | URL path changes, an `h1` with text | R W | D1 |
| 10 | cnn | On the article, scroll to the end | bottom reached (as 5) | R W | D1; dropped frames |
| 11 | yahoo | Open a news story from home | URL path changes, an article body with ≥500 characters | R W | D1; the W1 case |
| 12 | yahoo | Back, then Forward | Back: home URL and home's module present. Forward: the story again | R W | D1 |
| 13 | walmart | Search `headphones` (Enter) | URL `/search`, ≥5 product tiles | R W | D1 |
| 14 | walmart | Open a product, press Add to cart | product `h1` present; the cart count changes | R W | D1; the cart call must be in the recording, else not comparable |
| 15 | shopify | Open the header's first dropdown | a panel with `aria-expanded="true"` and ≥3 visible links | R W | |
| 16 | shopify | Cmd+click a header link into a new tab, switch to it, switch back | first tab not reloaded (no new document request), scroll kept | W | real window only |
| 17 | apple | Open the global nav flyout (hover or click a top item) | the flyout's panel visible with ≥3 links | R W | |
| 18 | apple | Open the iPhone page from the nav | URL path `/iphone/`, an `h1` or hero heading with text | R W | D1 |
| 19 | microsoft | Open the "All Microsoft" menu | `aria-expanded="true"`, ≥5 visible menu items | R W | |
| 20 | github | Open the header's Product dropdown | a menu with ≥3 visible items | R W | |
| 21 | github | Type `rust` in the header search | a suggestion list or search dialog with an input holding 4 characters | R W | |
| 22 | linkedin | Log-in page: fill the email and password fields | both fields present; value lengths 13 and 8; no submit | R W | never real credentials |
| 23 | facebook | Log-in page: fill the email and password fields | as 22 | R W | never real credentials |
| 24 | instagram | Log-in page: fill the username and password fields | as 22 | R W | never real credentials |
| 25 | netflix | Open "Sign In", fill the fields | as 22 | R W | D1 (the sign-in page) |
| 26 | x | Open the sign-in flow from home | a dialog or page with a text input that accepts 13 characters; no submit | R W | oracle blocked on the board: the Chrome column may read `blocked` |
| 27 | reddit | Open the first post from the front page | URL `/r/…/comments/…`, the post title present | R W | oracle blocked (403) on the board: as 26 |
| 28 | weather | Type `Boston` in the location search, pick the first suggestion | URL path `/weather/today/l/`, the location name present | R W | D1 |
| 29 | squarespace | Open Templates from the nav, scroll to the end | ≥10 template cards; bottom reached | R W | D1; dropped frames |
| 30 | lyft | Open the header's language menu | the menu's control has `aria-expanded="true"` and its panel shows ≥3 choices | R W | lyft's desktop nav has no dropdowns (checked in Chrome 148 on the board's recording) |

## Not in v1

- Any task that submits a form with personal data.
- Purchases and checkout past "add to cart".
- Captcha or challenge pages: a site that serves one is `blocked`, never solved.
- Tasks on sites outside the board's 20.
