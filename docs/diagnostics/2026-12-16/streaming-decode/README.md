# STREAMING-DECODE: design (parked)

Status: **parked: gain bounded by the whole-document parse** (lead, 2026-12-16). PR #1945 closed with no code. The design below stays here for reuse.

## Today (develop)

- h1 `read_body` and the h2 `collected` loop buffer the whole encoded body.
- Then `decode_content_encoding_capped` decodes it in one pass: gzip, deflate (zlib, then raw), or br.
- `rustkit-net::ResponseBody::Stream` exists, but nothing builds it.
- The engine reads the page with `html_text()`, then runs `Document::parse_html_scripted(&str)` on the whole document.
- So the parser cannot start before the last byte arrives, whatever the decoder does.

## Plan

1. A new `rustkit-http/src/decode.rs` with a push decoder. Its variants are Identity, Gzip, Deflate and Br, built from flate2's `write::{MultiGzDecoder, ZlibDecoder, DeflateDecoder}` and brotli's `DecompressorWriter`. It exposes `push(&[u8])` and `finish()`. Zstd joins once #1944 lands, as a separate small PR, with the same 8 MiB window cap. This PR does not stack on #1944.
2. Caps:
   - A counting sink returns `BodyTooLarge(max)` as soon as decoded output passes `max`. That is the same error as today, only raised earlier.
   - The encoded cap in `read_body` and h2 is unchanged.
3. Errors keep today's meaning and strings:
   - A decode error after some output: a warning, and the prefix is kept.
   - A decode error before any output: `InvalidResponse("Content-Encoding {enc}: {e}")`.
   - Deflate keeps encoded bytes until the first output. If zlib fails before any output, the decoder replays those bytes as raw deflate, exactly as the fallback does today.
4. `read_body` and the h2 loop feed each received chunk to the decoder, so decoding overlaps receiving. The buffered `send_request` collects the decoded output, so callers see the same `Response`, and `encoded_len` and the header removals stay the same.
5. Equivalence proof is a differential test. It runs today's whole-body decoder against the push decoder with 1-byte, fixed and random splits. The inputs are the fixture corpus plus truncated, oversized and garbage bodies. It compares bytes or error, and a mutated comparison is shown red first.
6. Consumer: an opt-in `send_request_streaming` sends decoded chunks over the existing `ResponseBody::Stream`. `bytes()` and `html_text()` drain it, so no caller changes.
7. Limit:
   - The parser is whole-document, so parser start moves only by the decode tail: decode time minus the overlap with receiving. Expect milliseconds per large page, not a step change.
   - The real first-bytes win needs an incremental parser, which is a separate row (INCREMENTAL-PARSE). It is not in this PR.
8. Counters per document, from the request start: `first_encoded_byte`, `first_decoded_byte`, `last_decoded_byte` and `parse_start`.
9. Measurement:
   - Pages: the 3 largest board HTML documents by encoded size, from the board HARs on aftermath.
   - Method: replay, develop vs branch. The counters are the result. Wall-clock is report-only, as paired runs.
   - Chrome 148.0.7778.216 reference first, on the same replay: `responseStart`, `responseEnd` and `domLoading`.
10. Tier full. Tests: rustkit-http and rustkit-net suites, plus the engine navigation filter, all on aftermath lanes.

## Size of the prize for INCREMENTAL-PARSE (measured 2026-12-16)

The question: would overlapping the HTML parse with the arrival of the main document gain anything? The most it can gain per page is min(receive window, parse time).

Sources:
- **Receive window:** Chrome for Testing 148.0.7778.216, from the live top-20 board run 20261216T044433Z (the `chrome.har.gz` files under `~/gate-queue/ae-out/board-br` on aftermath). This is Playwright's `responseEnd − responseStart` for the main document, so it runs from first byte to last byte.
  - The RustKit HAR cannot give this: it logs the whole fetch as `wait` with `receive` = 0, because the body is read whole.
- **Sizes:** from the RustKit HAR. Encoded is `bodySize`; decoded is `content.size`.
- **Parse time:** release build of develop ad8d3e8ab on an aftermath lane. It times `Document::parse_html_scripted(text, true)`, the call the engine makes, on each site's main-document body from the HAR. The figure is the median of 5 warm runs.
  - This is an offline timing of the same call. No parse counter exists in the engine today.
- **Script time:** the board capture's `script_stats.elapsed_ms`.

| site | encoded KB | decoded KB | Chrome receive ms (first→last byte) | RustKit parse ms | RustKit script ms | receive ÷ (parse+script) |
|---|---:|---:|---:|---:|---:|---:|
| apple | 41 | 246 | 19 | 2.7 | 295 | 0.06 |
| bing | 75 | 325 | 18 | 3.7 | 52 | 0.32 |
| cnn | 903 | 8058 | 87 | 95.3 | n/a | n/a |
| facebook | 76 | 383 | 449 | 4.7 | 575 | 0.77 |
| github | 92 | 525 | 51 | 4.9 | 1131 | 0.05 |
| google | 68 | 229 | 42 | 2.5 | 335 | 0.12 |
| instagram | 95 | 442 | 191 | 5.3 | 733 | 0.26 |
| linkedin | 15 | 137 | 4 | 1.3 | 167 | 0.02 |
| lyft | 110 | 409 | 35 | 4.6 | 2253 | 0.02 |
| microsoft | 35 | 279 | 19 | 3.0 | 5542 | 0.00 |
| netflix | 107 | 715 | 37 | 8.7 | 757 | 0.05 |
| reddit | 8 | 8 | 3 | 0.1 | 3335 | 0.00 |
| shopify | 116 | 875 | 30 | 9.1 | 2769 | 0.01 |
| squarespace | 82 | 589 | 58 | 5.2 | 2872 | 0.02 |
| walmart | 79 | 354 | 40 | 4.1 | 2262 | 0.02 |
| weather | 83 | 414 | 40 | 5.6 | 307 | 0.13 |
| wikipedia | 66 | 411 | 59 | 5.4 | 118 | 0.48 |
| x | 14 | 47 | n/a (oracle blocked) | 0.4 | 30 | n/a |
| yahoo | 187 | 669 | 130 | 7.7 | 199 | 0.63 |
| youtube | 81 | 887 | 204 | 10.6 | 2239 | 0.09 |

Reading:
- The parse is at most 11 ms on 19 of 20 sites. cnn, with an 8 MB document, is the exception at 95 ms.
- On cnn, the parse is roughly as long as the 87 ms receive window, so incremental parsing could save up to about 87 ms there. On every other site, the most it could save is about 11 ms.
- Script time runs from 30 ms to 5.5 s, and on most sites it is 10 to 1000 times the receive window.
- Conclusion: incremental parsing is not our bottleneck. Do not open INCREMENTAL-PARSE as a perf row. The time is in script and settle.

Caveats:
- reddit's 8 KB document is the 403 page, and the Chrome oracle was blocked on x, so neither is representative.
- cnn had no script time on this run (its capture failed).
- Receive times come from one live run, and live networks are noisy.
