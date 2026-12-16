# REQUEST-DEST-HEADERS: request headers by destination

Oracle: Chrome for Testing 148.0.7778.216 on aftermath (`probe.py chrome`, `chrome-148.json`).
HiWave: parity-capture from develop ad8d3e8ab (`hiwave-develop-ad8d3e8ab.json`) and from this branch
(`hiwave-fixed.json`). Same loopback page for all three. `compare.py chrome-148.json <build>...` lists every
difference.

## Before

Every request went out as a top-level navigation the user started: `Sec-Fetch-Dest: document`,
`-Mode: navigate`, `-Site: none`, `-User: ?1`, `Upgrade-Insecure-Requests: 1` and the HTML `Accept`.
That covered stylesheets, scripts, images, fonts, fetch() and XHR.

## After

Each of these now matches Chrome on Dest, Mode, Site, User, Upgrade-Insecure-Requests and Accept:

- stylesheet, classic script, module script, image (Dest/Mode/Site), font;
- fetch() in its default, `same-origin` and `no-cors` modes;
- sync and async XHR.

A page-set `Accept` (fetch and XHR) is kept. The iframe row is covered by a unit test with nested contexts
on (`HIWAVE_NESTED_CONTEXTS=1`); with them off, which is the default, HiWave does not fetch frames.

## Still different (deliberate)

- **Document `Accept`:** no `image/apng` and no `application/signed-exchange`. HiWave supports neither.
- **Image `Accept`:** no `image/avif`, because there is no AVIF decoder (`IMAGE_ACCEPT`).

## Still different (later rows)

- **A script's navigation** (`/r/script-nav.html`) reads `none` / `?1`. Chrome sends `same-origin` and no
  User. The engine's navigation has no initiator yet: row NAV-INITIATOR-METADATA.
- **`<script crossorigin>`** reads `no-cors`; Chrome sends `cors`.
- **No `Origin`** on CORS-mode subresources (module script, font, crossorigin script).
- **The `localhost` (cross-site) requests** were not made by either HiWave build, so they are not compared
  here. The cross-site values are covered by `rustkit-net` `fetch_metadata` unit tests.
- **Media range requests** read `empty` / `no-cors`; Chrome sends `video` / `audio`.
