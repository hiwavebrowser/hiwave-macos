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
- **Media range requests** read `empty` / `no-cors`; Chrome sends `video` / `audio` (fixed by MEDIA-DEST:
  `media_probe.mjs`, `chrome-148-media.json`).

## Follow-up rows

Each row is sized for one PR. Expected values come from the same probe against Chrome for Testing
148.0.7778.216.

**NAV-INITIATOR-METADATA:** navigations know who started them.
- Today, every top-level navigation reads `Sec-Fetch-Site: none` and `Sec-Fetch-User: ?1`. That includes a
  script's `location` change, a link click and a form submit.
- Chrome:
  - a navigation the user typed or bookmarked: `none` / `?1`;
  - a script's navigation with no gesture: `same-origin` (or its relation), no User;
  - a link click or form submit by the user: the relation, `?1`.
- Work:
  - carry the initiator document and a user-activation bit from `load_url`'s callers into the navigation
    `Request` (its `referrer` and a new flag);
  - `fetch_metadata::apply` already derives Site from `referrer`;
  - User becomes `?1` only when the flag is set.
- Test: the probe's `/r/script-nav.html` row, plus an engine test of a link click.

**SCRIPT-CROSSORIGIN-MODE:** `<script crossorigin>` (and `<img crossorigin>`, `<link crossorigin>`) is a CORS
request.
- Today it reads `no-cors`, the destination's default.
- Chrome: `Sec-Fetch-Mode: cors`, with `Origin`.
- Work: set `Request.mode = Some(Cors)` where the element carries the attribute, and apply the CORS check to
  the response.
- Test: the probe's `/r/cors.js` row.

**CORS-ORIGIN-HEADER:** CORS-mode subresources send `Origin`.
- Today, module scripts, fonts and crossorigin scripts send no `Origin`.
- Chrome sends the page's origin on each of them.
- Work: add `Origin` in `fetch_metadata::apply` when the mode is `cors` and the request is not a navigation,
  unless the caller set it (fetch/XHR already do).
- Test: the probe's `origin` column for `/r/module.js`, `/r/font.woff2` and `/r/cors.js`.

**MEDIA-DEST:** media range requests say what they are for.
- Today they read `Sec-Fetch-Dest: empty`.
- Chrome: `video` or `audio`, mode `no-cors`, `Accept: */*`, plus `Range`.
- Work: add `Video` and `Audio` destinations, set them at the media fetch (`rustkit-engine`, `get_for(...,
  Other)` with a Range header), and map both to the shield's Media type.
- Test: a probe page with `<video src>` against Chrome.
