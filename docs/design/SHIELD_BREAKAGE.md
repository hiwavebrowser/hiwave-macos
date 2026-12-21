# Shield breakage notice

Some sites break on purpose when ads are blocked: an anti-adblock script removes the page
(`document.body.remove()`) once its recovery requests fail. HiWave watches for this and offers a
per-site exception. It only suggests.

## What it watches

For the page a tab shows (`crates/hiwave-app/src/shield_breakage.rs`):

- Within 15 s after the shield blocked at least one request on the page, the document loses its
  `<body>` or `<html>`, or its element count falls below 10% of the page's peak (pages under 10
  elements are too small for the count rule). A navigation, a reload, `history.pushState` /
  `replaceState`, or a new document in between cancels it: a single-page app that clears and
  re-renders is not breaking. While a block is that recent, the app reads the page every 750 ms
  with a read-only script (document identity, URL, history length, whether `<html>` and `<body>`
  exist, element count).
- A request from the page to an anti-adblock beacon host while the shield is on. The list is
  `crates/hiwave-shield/data/anti_adblock_beacons.txt`; it starts with `error-report.com`. The
  request is blocked or allowed exactly as the filter lists say; the list only feeds the notice.

## What it does

- Shows a bar under the toolbar: "<site> may not work with ad blocking. [Allow on this site]
  [Keep blocking]". At most once per site per session; "Keep blocking" holds it back for that site
  for 30 days (`shield_notice_snoozed` in `settings.json`).
- "Allow on this site" adds a per-site shield exception, as the shield button does.
- Never adds an exception by itself. Sends nothing off the machine.
- Logs each detection locally: a `Shield breakage suspected` line (site, signal, whether the bar
  was shown) in the app log, and a `shield_breakage` line in the console-log file when
  `HIWAVE_CONSOLE_LOG=<path>` is set.
