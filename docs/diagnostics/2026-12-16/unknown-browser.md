# Unknown-browser arm: is HiWave served differently, or rendered wrong? (2026-12-16)

Report-only. Tool: `tools/served_diff/served_diff.py` (this PR). Run once, live, on aftermath,
2026-12-15 22:29-22:40 ET, on the real-site board's list (`websuite/realsite-top20.json`).
HiWave = the gate-banked `parity-capture` of batch 230 (develop `ad8d3e8ab`); Chrome = Chrome for
Testing 148.0.7778.216 (the pin), headless. One load per arm per site (chrome twice, for noise);
HARs and frames stay on aftermath (`~/gate-queue/ub-out/full`).

## Result

**No site in the top 20 serves HiWave's identity differently.** Zero SERVED-DIFFERENTLY verdicts:
wherever HiWave's served document differed from Chrome's, Chrome presenting HiWave's exact UA and
client hints got Chrome's document, not ours.

| verdict | sites |
|---|---|
| SAME-SERVED (11) | youtube, instagram, wikipedia, lyft, x, linkedin, yahoo, apple, netflix, github, cnn |
| ENGINE (7) | facebook, reddit, walmart, microsoft, shopify, squarespace, weather |
| SERVED-OTHER (2) | google, bing |
| SERVED-DIFFERENTLY | none |

Both SERVED-OTHER sites are explained by one header, not by the identity: HiWave sends
`Accept-Encoding: gzip, deflate` (Chrome: `gzip, deflate, br, zstd`).
- bing names `*.gz.js` bundles for us and `*.br.js` for Chrome (0 of 3 document scripts shared).
- google's `xjs` bundle path carries `/br=1/` for Chrome and drops it for us.
Same bytes of HTML within 1%, same status, same final URL. The pages still work (google's pixel diff
is 1.0%); bing's 28% is not explained by this alone.

So for the ENGINE sites, the server is not the excuse: the document matched Chrome's and our first
viewport differs by more than the board's 20% LOOKS RIGHT bound (and by more than Chrome's own
self-diff).

## Findings on identity (asked: does HiWave send client hints?)

Yes. HiWave already sends `Sec-CH-UA`, `Sec-CH-UA-Mobile` and `Sec-CH-UA-Platform` on every request to
a potentially trustworthy origin, and exposes `navigator.userAgentData` in secure contexts, all from
one profile (`crates/rustkit-common/src/identity.rs`, `docs/NETWORK_IDENTITY.md`). Measured from the
binary by a loopback probe (not read from source):

| header / value | hiwave | chrome (headed identity) | chrome-as-hiwave |
|---|---|---|---|
| `user-agent` | `... Chrome/148.0.0.0 Safari/537.36 HiWave/1.6.0` | `... Chrome/148.0.0.0 Safari/537.36` | same as hiwave |
| `sec-ch-ua` | `"HiWave";v="1", "Chromium";v="148", "Not_A Brand";v="99"` | `"Not/A)Brand";v="99", "Chromium";v="148"` | same as hiwave |
| `sec-ch-ua-mobile` / `-platform` | `?0` / `"macOS"` | `?0` / `"macOS"` | same |
| `accept` (document) | `text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8` | adds `image/apng`, `application/signed-exchange;v=b3;q=0.7` | Chrome's |
| `accept-language` | `en-US,en;q=0.9` | `en-US` | Chrome's |
| `accept-encoding` | `gzip, deflate` | `gzip, deflate, br, zstd` | Chrome's |
| `userAgentData.getHighEntropyValues` | brands + fullVersionList (HiWave 1.6.0, Chromium 148.0.0.0), architecture `arm`, bitness `64`, uaFullVersion `148.0.0.0`; **no `platformVersion`** | all keys incl. `platformVersion` | HiWave's values; `platformVersion` `""` |

The common prefix `Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko)`
is elided above; it is identical in all three.

Other differences found on the way (not fixed here; candidates for rows):
1. **Accept-Encoding without `br`/`zstd`** is the only cause of a served difference in this run
   (google, bing). Both serve a different bundle; any site that serves br-only assets to Chrome-class
   UAs would serve us a fallback or nothing.
2. **Every request is sent with navigation fetch metadata.** The probe's synchronous XHR went out with
   `Sec-Fetch-Dest: document`, `Sec-Fetch-Mode: navigate`, `Sec-Fetch-Site: none`, `Sec-Fetch-User: ?1`,
   `Upgrade-Insecure-Requests: 1` and the HTML `Accept`, because those are the defaults for any request
   that does not set them (`crates/rustkit-http/src/lib.rs`, the `ORDERED` and `ORDERED_H2` lists), and
   no loader sets them per destination. A site enforcing a Fetch Metadata resource-isolation policy
   would refuse our subresource and API calls; this run did not catch one (the document-level verdict
   does not look at subresource answers, and HiWave's HAR does not record wire-default headers).
3. HiWave does not send high-entropy hints when a site asks with `Accept-CH` (Chrome does), and its
   `getHighEntropyValues` has no `platformVersion`.

## Per site

Columns: each arm's top-level status, gate kind if any, HTML size, and number of script URLs the
served HTML names; 403+429 answers per arm; scripts fetched and their KB (report-only: our engine
decides what it fetches); pixel diff of the first viewport HiWave vs Chrome, with Chrome a vs Chrome b
in brackets.

| site | verdict | chrome | hiwave | chrome-as-hiwave | 403/429 c/h/ch | fetched scripts c/h/ch (KB) | pixel h-c (c-c) | why |
|---|---|---|---|---|---|---|---|---|
| google | SERVED-OTHER | 200 231K 2s | 200 230K 2s | 200 230K 2s | 0+0/0+0/0+0 | 10 (2423)/3 (1476)/10 (2423) | 1.0% (0.8%) | doc scripts J=0.33 |
| youtube | SAME-SERVED | 200 889K 6s | 200 891K 7s | 200 891K 6s | 6+0/6+0/0+0 | 20 (13248)/18 (13018)/20 (13248) | 0.5% (0.0%) |  |
| facebook | ENGINE | 200 383K 2s | 200 383K 2s | 200 383K 2s | 0+0/0+0/0+0 | 23 (5310)/22 (4753)/23 (5310) | 31.1% (1.1%) | served the same; pixel 31.1% > 20% |
| instagram | SAME-SERVED | 200 442K 14s | 200 442K 14s | 200 445K 14s | 0+0/0+0/0+0 | 29 (7067)/27 (6410)/29 (7067) | 0.7% (8.1%) |  |
| wikipedia | SAME-SERVED | 200 412K 1s | 200 412K 1s | 200 412K 1s | 0+0/0+0/0+0 | 3 (1407)/3 (1278)/2 (1170) | 6.2% (0.0%) |  |
| lyft | SAME-SERVED | 200 409K 27s | 200 409K 27s | 200 409K 27s | 0+0/0+0/0+0 | 60 (9399)/58 (10249)/60 (9397) | 10.3% (0.0%) |  |
| reddit | ENGINE | 200 8K 0s | 200 8K 0s | 200 8K 0s | 0+0/0+0/1+0 | 9 (6054)/13 (4619)/8 (6143) | 38.6% (21.4%) | served the same; pixel 38.6% > 21% |
| x | SAME-SERVED | 200 48K 0s | 200 48K 0s | 200 48K 0s | 0+0/0+0/0+0 | 128 (4911)/126 (4906)/128 (4907) | 16.5% (0.0%) |  |
| linkedin | SAME-SERVED | 200 138K 2s | 200 138K 2s | 200 138K 2s | 0+0/3+0/0+0 | 10 (4376)/3 (980)/10 (4376) | 18.3% (0.0%) |  |
| yahoo | SAME-SERVED | 200 676K 38s | 200 678K 38s | 200 683K 38s | 0+0/0+0/0+0 | 143 (11940)/94 (8814)/186 (16827) | 15.2% (28.9%) |  |
| bing | SERVED-OTHER | 200 225K 3s | 200 224K 3s | 200 222K 3s | 0+0/0+0/0+0 | 86 (10988)/38 (2318)/84 (10927) | 28.1% (0.0%) | doc scripts J=0.00 |
| walmart | ENGINE | 200 354K 120s | 200 354K 120s | 200 356K 120s | 0+0/0+0/0+0 | 246 (11052)/243 (9664)/246 (11052) | 50.8% (10.6%) | served the same; pixel 50.8% > 20% |
| microsoft | ENGINE | 200 279K 67s | 200 279K 67s | 200 279K 67s | 0+0/0+0/0+0 | 172 (9864)/150 (7067)/172 (9864) | 52.7% (1.3%) | served the same; pixel 52.7% > 20% |
| apple | SAME-SERVED | 200 247K 12s | 200 247K 12s | 200 247K 12s | 0+0/0+0/0+0 | 19 (1100)/19 (1100)/19 (1100) | 8.4% (4.4%) |  |
| netflix | SAME-SERVED | 200 715K 2s | 200 715K 2s | 200 715K 2s | 0+0/0+0/0+0 | 33 (11917)/20 (6911)/33 (11903) | 7.2% (0.0%) |  |
| github | SAME-SERVED | 200 526K 5s | 200 526K 5s | 200 526K 5s | 0+0/0+0/0+0 | 53 (6724)/53 (7167)/53 (6724) | 4.6% (0.0%) |  |
| shopify | ENGINE | 200 875K 3s | 200 875K 3s | 200 875K 3s | 0+0/0+0/0+0 | 73 (3311)/72 (3487)/73 (3311) | 83.9% (12.6%) | served the same; pixel 83.9% > 20% |
| squarespace | ENGINE | 200 590K 19s | 200 590K 19s | 200 590K 19s | 0+0/0+0/0+0 | 54 (10168)/49 (10098)/54 (10168) | 77.2% (8.4%) | served the same; pixel 77.2% > 20% |
| cnn | SAME-SERVED | 200 8057K 1s | 200 8057K 1s | 200 8057K 1s | 0+0/0+0/0+0 | 21 (12871)/8 (2949)/21 (12871) | 18.4% (0.0%) |  |
| weather | ENGINE | 200 391K 53s | 200 391K 53s | 200 391K 53s | 0+0/0+0/3+0 | 181 (27475)/52 (2424)/220 (33973) | 29.6% (16.8%) | served the same; pixel 29.6% > 20% |

## What this measures and what it does not

- Served signals are document-level: status and final URL through HTTP redirects, HTML bytes, the
  script URLs the HTML names, challenge / unsupported-browser / consent pages. A site that sniffs only
  in later XHRs, or in script it runs, is not caught (that difference would show as ENGINE).
- chrome-as-hiwave matches HiWave on UA, `Sec-CH-UA*` and `navigator.userAgentData` (checked against
  the binary before the run; the run stops if they differ). It keeps Chrome's TLS, HTTP/2 shape,
  `Accept`, `Accept-Language` and `Accept-Encoding`. That is the point (identity vs the rest), and why
  SERVED-OTHER exists.
- One live load per arm; noise for HTML size and script sets comes from the two Chrome loads.
- Chrome runs headless with its headed identity (`HeadlessChrome/` read as `Chrome/`, as the board's
  `REALSITE_ORACLE_HEADED_UA` does).
- 403/429 counts: youtube 6/6/0 (Chrome a / HiWave / chrome-as-hiwave), linkedin 0/3/0, weather 0/0/3,
  reddit 0/0/1. Small, mixed across arms; not attributed.
