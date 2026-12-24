# Network identity: HiWave's compatibility profile

HiWave identifies itself the same way everywhere: one **compatibility profile**,
a Chromium-family identity branded HiWave. The HTTP `User-Agent` header, the
`Sec-CH-UA` client hints, `navigator.userAgent` and the rest of `navigator`
all come from one source, `crates/rustkit-common/src/identity.rs`, so they
cannot disagree.

## Why this profile

Until 2026-12 the app sent a Safari 17.4 user agent
(`... AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.4 Safari/605.1.15 HiWave/1.0`)
while `navigator.userAgent` said `RustKit/1.0` and no client hints were sent.
Neither matched how we connect (rustls with the `h2` crate) or each other.
Anti-bot systems score exactly that kind of mismatch.

The owner's decision (2026-12-09): HiWave identifies honestly, with a HiWave user
agent carrying a Chrome-compatible token, so what we claim matches how we
actually connect. Sites branch on the Chrome token for compatibility; the
`HiWave` product token and brand say what we are. This follows the
honest-networking rule: compatibility profiles are fine if they are coherent,
frozen per document and disclosed. No faked tokens, no challenge solving, no
TLS/JA3 spoofing, and no per-site bot-detection special cases.

## The profile (frozen)

| Surface | Value (macOS) |
|---|---|
| HTTP `User-Agent` and `navigator.userAgent` | `Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/148.0.0.0 Safari/537.36 HiWave/1.7.0` |
| `navigator.appVersion` | the user agent without its leading `Mozilla/` |
| `navigator.vendor` | `Google Inc.` |
| `navigator.platform` | `MacIntel` |
| `navigator.product` / `productSub` | `Gecko` / `20030107` |
| `navigator.appName` / `appCodeName` | `Netscape` / `Mozilla` |
| `Sec-CH-UA` | `"HiWave";v="1", "Chromium";v="148", "Not_A Brand";v="99"` |
| `Sec-CH-UA-Mobile` | `?0` |
| `Sec-CH-UA-Platform` | `"macOS"` |
| `navigator.userAgentData.brands` | the `Sec-CH-UA` list, as objects |
| `navigator.userAgentData.mobile` / `platform` | `false` / `macOS` |
| `getHighEntropyValues` | `architecture` (`arm` or `x86`, the real CPU), `bitness` `64`, `model` `""`, `wow64` `false`, `formFactors` `["Desktop"]`, `uaFullVersion` `148.0.0.0`, `fullVersionList` `HiWave 1.7.0, Chromium 148.0.0.0, Not_A Brand 99.0.0.0`; `platformVersion` is not reported |

Windows and Linux builds use Chromium's frozen platform strings
(`Windows NT 10.0; Win64; x64` / `X11; Linux x86_64`) and platforms
(`Windows` / `Linux`).

The frozen numbers:

- **Chrome major 148**: the campaign's pinned oracle, Chrome for Testing
  148.0.7778.216. It moves only when the pin moves, in its own PR.
- **HiWave 1.7.0**: the last promoted release, the workspace's Cargo version
  (`[workspace.package] version`, which `HIWAVE_VERSION` reads). The release
  promotion PR bumps it, CHANGELOG.md and this table together. The build's
  commit is shown on the About page, never in the User-Agent.

Chromium-derived values (`appVersion` derivation, `vendor`, `productSub`,
`platform`, the client-hint header names and their lowercase spelling on
HTTP/1.1, `userAgentData` only in a secure context) were measured from
Chromium 143.0.7499.4 (Playwright's build; the pinned 148 binary is not on
the MacBook) loading a loopback page. Edge and other Chromium-family browsers
add their own brand beside `Chromium` the same way the profile adds `HiWave`.

### What each token claims

- `Mozilla/5.0`, `AppleWebKit/537.36 (KHTML, like Gecko)`, `Chrome/148.0.0.0`,
  `Safari/537.36` and the `Chromium` brand are the compatibility class:
  the frozen string every Chromium-family browser sends. HiWave does not
  claim to be Google Chrome: there is no `Google Chrome` brand.
- `HiWave/1.7.0` and the `HiWave` brand are the product.
- `navigator.vendor` `Google Inc.` is what every Chromium-family browser
  reports; an empty vendor beside a Chrome token is itself an incoherence.
- No Safari claim remains: no `AppleWebKit/605.1.15`, no `Version/x`.

## Where it applies

- Every request the engine's loader makes: top-level documents,
  subresources, `fetch()` and `XMLHttpRequest`, and worker fetches all go
  through the same `ResourceLoader` and `rustkit_http::Client`, built with
  `EngineConfig::user_agent` (the profile by default).
- Client hints (`sec-ch-ua`, `sec-ch-ua-mobile`, `sec-ch-ua-platform`) go
  on every request to a potentially trustworthy origin (https, and http to
  loopback), as Chromium sends them by default. No high-entropy hint is sent
  unasked; `Accept-CH` is not acted on.
- A caller's own `User-Agent` or `Sec-CH-UA*` header is never sent: the
  identity is the client's.
- `navigator` in each document and same-origin frame, and
  `navigator.userAgent` / `appVersion` in its workers.
- Downloads (`DownloadManager`) use the client default, the same profile.
- `parity-capture --url`, `hiwave-smoke` with a URL and the real-site board's
  access probe present the same profile, so measurements see what users get.

A host that configures any other user agent (tests, fixture captures as
`ParityCapture/1.0`, the chrome view's `HiWave/1.0 RustKit-Chrome/1.0`) gets
that string on the wire and on `navigator.userAgent`, with no client hints,
no `navigator.vendor` and no `userAgentData`, so the header and the page
still agree.

## Frozen per document

The identity is fixed when a document's bindings are built, before its
scripts run, and does not change for the life of the document. Nothing
retries a request with another identity, and no identity cycles on a
failure.

## Per-site overrides

None. The 2026-10-22 decision put per-site user-agent overrides out, and
nothing here adds one. A site that blocks HiWave is recorded as blocked.

## What stays honest about the connection

The TLS stack stays rustls and HTTP/2 stays the `h2` crate. Their
fingerprints are what they are; a site that blocks on the handshake may keep
blocking. That is the honest outcome, not a bug to mask.

## Changing the profile

Any change to a value in the table is a profile change: edit
`identity.rs` and this table in the same PR, with a release-notes line.
`scripts/tests/test_network_identity.py` checks that no source claims Safari,
that the board's probe UA matches, and that this doc names the frozen Chrome
major and HiWave version the code uses.
