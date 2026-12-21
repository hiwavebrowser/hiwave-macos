# Shield breakage notice

Some sites break on purpose when ads are blocked: an anti-adblock script removes the page
(`document.body.remove()`) once its recovery requests fail. HiWave watches for this and offers a
per-site exception. It only suggests.

## What it watches

For the page a tab shows (`crates/hiwave-app/src/shield_breakage.rs`):

- Within 15 s after the shield blocked at least one request on the page, the document loses its
  `<body>` or `<html>`, or its element count falls below 10% of the page's peak (pages under 10
  elements are too small for the count rule), on two samples in a row: a `document.open()` or an
  app swapping its root is empty for a moment only. A navigation, a reload, `history.pushState` /
  `replaceState`, or a new document in between cancels it: a single-page app that clears and
  re-renders is not breaking. While a block is that recent, the app reads the page every 750 ms
  with a read-only script (document identity, URL, history length, whether `<html>` and `<body>`
  exist, element count): at most 20 times per document, and not later than 60 s after its first
  block.
- A request from the page to an anti-adblock beacon host, once the shield has blocked something on
  that page. The list is `crates/hiwave-shield/data/anti_adblock_beacons.txt`; it starts with
  `error-report.com`. The request is blocked or allowed exactly as the filter lists say; the list
  only feeds the notice.

## What it does

- Shows a bar under the toolbar: "<site> may not work with ad blocking. [Allow on this site]
  [Keep blocking]". At most once per site per session; "Keep blocking" holds it back for that site
  for 30 days (`shield_notice_snoozed` in `settings.json`).
- The bar hides on a navigation or a tab switch.
- "Allow on this site" adds a per-site shield exception, as the shield button does.
- Never adds an exception by itself. Sends nothing off the machine.
- Logs each detection locally: a `Shield breakage suspected` line (site, signal, whether the bar
  was shown) in the app log, and a `shield_breakage` line in the console-log file when
  `HIWAVE_CONSOLE_LOG=<path>` is set.

## Limits

The probe runs in the page's own script world, and a page can also simply remove its body after a
block: a site can make HiWave show "Allow on this site" for it, once per session. The user still
has to click it, and the exception only stops blocking on that site.
